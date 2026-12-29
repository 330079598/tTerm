//! What the library does to a command: favoriting, deleting and inserting it,
//! or handing it to the compose bar.
//!
//! Every write goes through the backend and every effect on the terminal goes
//! through the window's hooks; this module owns the order of those calls and
//! the state they leave behind.

use gpui_kit::{ClipboardItem, Context, Window};
use tterm_core::command_library::models::{CommandVariable, SavedCommand};
use tterm_core::command_library::recent::create_command_draft;
use tterm_core::command_library::variables::active_variables;
use tterm_core::i18n::keys;
use tterm_ui::components::toast::ToastVariant;

use super::LibraryConfirm;
use super::variables_dialog::{InsertDestination, VariablesOptions, VariablesState};
use super::{CommandLibraryView, data};

impl CommandLibraryView {
    /// Marks or unmarks a saved command as a favorite.
    pub(super) fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.favorite_pending.is_some() {
            return;
        }
        let Some(command) = self.commands.iter().find(|command| command.id == id) else {
            return;
        };
        let favorite = !command.is_favorite;
        self.favorite_pending = Some(id.to_owned());
        let result = self.backend.set_favorite(id, favorite);
        match result {
            Ok(saved) => data::apply_saved_command(&mut self.commands, saved),
            Err(error) => self.toast(
                ToastVariant::Destructive,
                keys::command_library::MESSAGE_FAVORITE_FAILED,
                Some(error),
                cx,
            ),
        }
        self.favorite_pending = None;
        cx.notify();
    }

    /// Stars a recent run, saving it first when the library does not hold it.
    pub(super) fn toggle_recent_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.favorite_pending.is_some() {
            return;
        }
        let Some(recent) = self
            .recent_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
        else {
            return;
        };
        self.favorite_pending = Some(id.to_owned());
        let existing = data::saved_command_for_recent(&self.commands, &recent).cloned();
        let result = match existing {
            Some(command) => self.backend.set_favorite(&command.id, !command.is_favorite),
            None => {
                let draft =
                    create_command_draft(&recent.command_text, recent.profile_id.as_deref());
                self.backend.save_command(draft_to_input(&draft))
            }
        };
        match result {
            Ok(saved) => {
                let message = if saved.is_favorite {
                    keys::command_library::MESSAGE_FAVORITE_ADDED
                } else {
                    keys::command_library::MESSAGE_FAVORITE_REMOVED
                };
                data::apply_saved_command(&mut self.commands, saved);
                self.clamp_selection();
                self.toast(ToastVariant::Default, message, None, cx);
            }
            Err(error) => self.toast(
                ToastVariant::Destructive,
                keys::command_library::MESSAGE_FAVORITE_FAILED,
                Some(error),
                cx,
            ),
        }
        self.favorite_pending = None;
        cx.notify();
    }

    /// Asks for a confirmation before deleting a saved command.
    pub(super) fn ask_delete(
        &mut self,
        command: &SavedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm = Some(LibraryConfirm::Delete(command.clone()));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Deletes a saved command and clears it from the list.
    pub(super) fn delete_command(&mut self, command: &SavedCommand, cx: &mut Context<Self>) {
        match self.backend.delete_command(&command.id) {
            Ok(_) => {
                self.commands.retain(|candidate| candidate.id != command.id);
                self.mcp_enabled_snippets
                    .retain(|candidate| candidate != &command.id);
                if self.selected_saved.as_deref() == Some(command.id.as_str()) {
                    self.selected_saved = None;
                }
                self.clamp_selection();
                self.toast(
                    ToastVariant::Default,
                    keys::command_library::MESSAGE_DELETED,
                    None,
                    cx,
                );
            }
            Err(error) => self.toast(
                ToastVariant::Destructive,
                keys::command_library::MESSAGE_DELETE_FAILED,
                Some(error),
                cx,
            ),
        }
        cx.notify();
    }

    /// Inserts a saved command: asking for its variables or a confirmation
    /// first when it has either.
    pub(super) fn insert_saved(
        &mut self,
        command: &SavedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let variables = active_variables(&command.command_text, &command.variables);
        if !variables.is_empty() {
            self.open_variables(command, variables, InsertDestination::Terminal, window, cx);
            return;
        }
        if command.confirm_before_run {
            self.confirm = Some(LibraryConfirm::Insert(command.clone()));
            self.focus_dialog(window, cx);
            cx.notify();
            return;
        }
        if self.insert_now(
            Some(command.id.clone()),
            command.command_text.clone(),
            window,
            cx,
        ) {
            self.close(window, cx);
        }
    }

    /// Opens the variables dialog, asking for the values before `destination`
    /// receives the substituted text.
    fn open_variables(
        &mut self,
        command: &SavedCommand,
        variables: Vec<CommandVariable>,
        destination: InsertDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let no_value = self.text(cx, keys::command_library::VARIABLES_NO_VALUE);
        let options = VariablesOptions {
            destination,
            no_value: &no_value,
        };
        self.variables = Some(VariablesState::new(
            command, variables, options, self.theme, window, cx,
        ));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Types one command into the terminal and records the use.
    pub(super) fn insert_now(
        &mut self,
        id: Option<String>,
        command_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !(self.hooks.on_insert_command)(command_text, id.clone(), window, cx) {
            self.toast(
                ToastVariant::Destructive,
                keys::command_library::MESSAGE_INSERT_FAILED,
                None,
                cx,
            );
            return false;
        }
        if let Some(id) = &id {
            self.note_use(id, cx);
        }
        self.toast(
            ToastVariant::Default,
            keys::command_library::MESSAGE_INSERTED,
            None,
            cx,
        );
        true
    }

    /// Counts one insertion in the backend and in the listed command.
    fn note_use(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.backend.record_use(id) {
            eprintln!("tterm-gpui: failed to record a saved command use: {error}");
        }
        if let Some(command) = self
            .commands
            .iter_mut()
            .find(|candidate| candidate.id == id)
        {
            command.use_count += 1;
            command.last_used_at = Some(chrono::Utc::now().timestamp_millis());
        }
        cx.notify();
    }

    /// Hands a saved command to the compose bar, asking for its variables
    /// first when it has any, and counting the use as an insertion does.
    pub(super) fn load_in_composer_saved(
        &mut self,
        command: &SavedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let variables = active_variables(&command.command_text, &command.variables);
        if !variables.is_empty() {
            self.open_variables(command, variables, InsertDestination::Composer, window, cx);
            return;
        }
        self.hand_to_composer(command, command.command_text.clone(), window, cx);
    }

    /// Records the use and hands `command_text` to the compose bar.
    pub(super) fn hand_to_composer(
        &mut self,
        command: &SavedCommand,
        command_text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_use(&command.id, cx);
        self.load_in_composer(command_text, command.confirm_before_run, window, cx);
    }

    /// Hands a command to the compose bar without running it.
    pub(super) fn load_in_composer(
        &mut self,
        command_text: String,
        guarded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(hook) = self.hooks.on_load_in_composer.clone() {
            hook(command_text, guarded, window, cx);
        }
        self.close(window, cx);
    }

    /// Copies a command to the clipboard.
    pub(super) fn copy_command(&mut self, command_text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(command_text));
        cx.notify();
    }

    /// Finishes a confirmed insertion.
    pub(super) fn confirm_insert(
        &mut self,
        command: &SavedCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.insert_now(
            Some(command.id.clone()),
            command.command_text.clone(),
            window,
            cx,
        ) {
            self.close(window, cx);
        }
    }
}

/// The save input for a generated draft.
fn draft_to_input(
    draft: &tterm_core::command_library::recent::CommandDraft,
) -> tterm_core::command_library::models::SaveCommandInput {
    tterm_core::command_library::models::SaveCommandInput {
        id: None,
        name: draft.name.clone(),
        command_text: draft.command_text.clone(),
        description: draft.description.clone(),
        tags: draft.tags.clone(),
        scope_type: draft.scope_type.clone(),
        scope_id: draft.scope_id.clone(),
        is_favorite: draft.is_favorite,
        confirm_before_run: None,
        variables: None,
    }
}
