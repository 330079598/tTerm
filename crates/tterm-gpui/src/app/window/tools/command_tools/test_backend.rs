//! The command library's backend over memory, for the window tests.
//!
//! A window test that opened the library with the production backend would
//! read and write the real application database. This backend keeps the saved
//! commands in the window instead, so every test starts from an empty library
//! and no test can see another's rows.

use std::cell::RefCell;

use tterm_core::command_library::models::{SaveCommandInput, SavedCommand};

use crate::command_library::CommandLibraryBackend;
use crate::command_library::data::sort_saved_commands;

/// One saved command's state kept in memory.
#[derive(Default)]
struct State {
    commands: Vec<SavedCommand>,
    tags: Vec<String>,
    mcp_enabled_snippets: Vec<String>,
    /// A monotonic clock, so saved commands order deterministically.
    clock: i64,
}

/// The isolated backend the window tests inject in place of the app database.
#[derive(Default)]
pub(super) struct TestCommandLibraryBackend {
    state: RefCell<State>,
}

/// Tags deduplicated by spelling, as the core service stores them.
fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty()
            || normalized
                .iter()
                .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            continue;
        }
        normalized.push(tag.to_owned());
    }
    normalized
}

impl CommandLibraryBackend for TestCommandLibraryBackend {
    fn list_commands(&self) -> Result<Vec<SavedCommand>, String> {
        let mut commands = self.state.borrow().commands.clone();
        sort_saved_commands(&mut commands);
        Ok(commands)
    }

    fn list_tags(&self) -> Result<Vec<String>, String> {
        Ok(self.state.borrow().tags.clone())
    }

    fn create_tag(&self, tag: &str) -> Result<String, String> {
        let tag = tag.trim();
        if tag.is_empty() || tag.chars().count() > 64 {
            return Err("Tag must contain between 1 and 64 characters".to_owned());
        }
        let mut state = self.state.borrow_mut();
        if !state
            .tags
            .iter()
            .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            state.tags.push(tag.to_owned());
        }
        Ok(tag.to_owned())
    }

    fn rename_tag(&self, old_tag: &str, new_tag: &str) -> Result<Vec<String>, String> {
        let new_tag = self.create_tag(new_tag)?;
        let mut state = self.state.borrow_mut();
        for command in &mut state.commands {
            for tag in &mut command.tags {
                if tag.to_lowercase() == old_tag.to_lowercase() {
                    *tag = new_tag.clone();
                }
            }
        }
        state
            .tags
            .retain(|candidate| candidate.to_lowercase() != old_tag.to_lowercase());
        if !state
            .tags
            .iter()
            .any(|candidate| candidate.to_lowercase() == new_tag.to_lowercase())
        {
            state.tags.push(new_tag);
        }
        Ok(state.tags.clone())
    }

    fn delete_tag(&self, tag: &str) -> Result<Vec<String>, String> {
        let mut state = self.state.borrow_mut();
        for command in &mut state.commands {
            command
                .tags
                .retain(|candidate| candidate.to_lowercase() != tag.to_lowercase());
        }
        state
            .tags
            .retain(|candidate| candidate.to_lowercase() != tag.to_lowercase());
        Ok(state.tags.clone())
    }

    fn save_command(&self, input: SaveCommandInput) -> Result<SavedCommand, String> {
        let mut state = self.state.borrow_mut();
        let existing = input.id.as_ref().and_then(|id| {
            state
                .commands
                .iter()
                .find(|command| &command.id == id)
                .cloned()
        });
        if input.name.trim().is_empty() {
            return Err("A command needs a name".to_owned());
        }
        if input.command_text.trim().is_empty() {
            return Err("A command needs its command text".to_owned());
        }
        state.clock += 1;
        let now = state.clock;
        let tags = normalize_tags(input.tags);
        let command = SavedCommand {
            id: existing
                .as_ref()
                .map(|command| command.id.clone())
                .unwrap_or_else(|| format!("cmd-{now}")),
            name: input.name.trim().to_owned(),
            command_text: input.command_text,
            description: input.description.trim().to_owned(),
            scope_type: input.scope_type.trim().to_owned(),
            scope_id: input
                .scope_id
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            shell_type: "any".to_owned(),
            platform: "any".to_owned(),
            is_favorite: input.is_favorite,
            confirm_before_run: input.confirm_before_run.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .is_some_and(|command| command.confirm_before_run)
            }),
            sort_order: existing.as_ref().map_or(0, |command| command.sort_order),
            use_count: existing.as_ref().map_or(0, |command| command.use_count),
            last_used_at: existing.as_ref().and_then(|command| command.last_used_at),
            created_at: existing.as_ref().map_or(now, |command| command.created_at),
            updated_at: now,
            tags: tags.clone(),
            variables: input.variables.unwrap_or_else(|| {
                existing
                    .map(|command| command.variables)
                    .unwrap_or_default()
            }),
        };
        for tag in &tags {
            if !state
                .tags
                .iter()
                .any(|existing| existing.to_lowercase() == tag.to_lowercase())
            {
                state.tags.push(tag.clone());
            }
        }
        match state
            .commands
            .iter_mut()
            .find(|candidate| candidate.id == command.id)
        {
            Some(stored) => *stored = command.clone(),
            None => state.commands.push(command.clone()),
        }
        sort_saved_commands(&mut state.commands);
        Ok(command)
    }

    fn delete_command(&self, id: &str) -> Result<bool, String> {
        let mut state = self.state.borrow_mut();
        let before = state.commands.len();
        state.commands.retain(|command| command.id != id);
        state.mcp_enabled_snippets.retain(|snippet| snippet != id);
        Ok(state.commands.len() != before)
    }

    fn set_favorite(&self, id: &str, favorite: bool) -> Result<SavedCommand, String> {
        let mut state = self.state.borrow_mut();
        state.clock += 1;
        let now = state.clock;
        let Some(command) = state.commands.iter_mut().find(|command| command.id == id) else {
            return Err("Saved command not found".to_owned());
        };
        command.is_favorite = favorite;
        command.updated_at = now;
        Ok(command.clone())
    }

    fn record_use(&self, id: &str) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        let Some(command) = state.commands.iter_mut().find(|command| command.id == id) else {
            return Ok(());
        };
        command.use_count += 1;
        Ok(())
    }

    fn mcp_enabled_snippet_ids(&self) -> Result<Vec<String>, String> {
        Ok(self.state.borrow().mcp_enabled_snippets.clone())
    }

    fn set_mcp_enabled_snippet(&self, id: &str, enabled: bool) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.mcp_enabled_snippets.retain(|snippet| snippet != id);
        if enabled {
            state.mcp_enabled_snippets.push(id.to_owned());
        }
        Ok(())
    }
}
