//! Hooks in an agent's JSON settings file. tTerm adds one handler per event
//! and recognizes its handlers by the report they write, leaving every other
//! hook as it is.
//!
//! Two layouts are supported: `NestedGroups` (`<root_key>.<Event>` lists groups
//! with a `hooks` handler array, as Claude Code and Codex use) and
//! `FlatCommands` (`<root_key>.<Event>` lists command objects directly, as
//! Antigravity CLI and custom agents use).

use crate::agents::custom::HookTransport;
use crate::agents::custom::JsonHookSchema;
use crate::agents::integration::IntegrationState;
use crate::agents::integration::REPORT_ARG;
use crate::agents::integration::REPORT_MARKER;
use crate::agents::integration::json::Json;
use crate::agents::integration::json::Object;
use crate::agents::integration::transport;

/// How a hook command is built from an agent report state.
#[derive(Clone)]
pub(super) struct HookCommand {
    pub agent_id: String,
    pub transport: HookTransport,
    pub process_name: String,
}

/// The Windows-only command that replaces the POSIX one, for agents that
/// read a separate field for it.
#[derive(Clone)]
pub(super) enum HookWindowsCommand {
    /// Run tTerm itself with `--agent-report <agent> <state>`.
    AgentReport { agent_id: String },
}

impl HookWindowsCommand {
    fn command(&self, state: &str) -> Result<Option<String>, String> {
        match self {
            HookWindowsCommand::AgentReport { agent_id } => {
                Ok(transport::windows_report_command(agent_id, state))
            }
        }
    }
}

/// The hooks tTerm installs into one agent.
#[derive(Clone)]
pub(super) struct HookSet {
    /// The settings file under the agent's config directory.
    pub file: String,
    /// The top-level key holding the hooks object.
    pub root_key: String,
    /// Each hook event tTerm listens to and the state it reports.
    pub events: Vec<(String, String)>,
    /// The JSON layout of the agent's hooks.
    pub schema: JsonHookSchema,
    /// Whether installing into a file without `"version"` sets `"version": 1`.
    pub include_version: bool,
    /// Whether flat command handlers carry `"type": "command"`.
    pub include_type_in_flat: bool,
    /// How each event's command reports its state.
    pub command: HookCommand,
    /// The command that replaces it on Windows, for agents that read one.
    pub command_windows: Option<HookWindowsCommand>,
}

impl HookSet {
    /// The handler object tTerm adds for `state`.
    fn handler(&self, state: &str) -> Result<Json, String> {
        let mut handler = Object::new();
        if self.schema == JsonHookSchema::NestedGroups || self.include_type_in_flat {
            handler.insert("type".to_string(), Json::String("command".to_string()));
        }
        handler.insert(
            "command".to_string(),
            Json::String(transport::command(
                &self.command.agent_id,
                &self.command.transport,
                &self.command.process_name,
                state,
            )?),
        );
        if let Some(windows) = &self.command_windows
            && let Some(command) = windows.command(state)?
        {
            handler.insert("commandWindows".to_string(), Json::String(command));
        }
        Ok(Json::Object(handler))
    }

    /// The entry tTerm appends to one event's list.
    fn entry(&self, state: &str) -> Result<Json, String> {
        let handler = self.handler(state)?;
        match self.schema {
            JsonHookSchema::NestedGroups => {
                let mut group = Object::new();
                group.insert("hooks".to_string(), Json::Array(vec![handler]));
                Ok(Json::Object(group))
            }
            JsonHookSchema::FlatCommands => Ok(handler),
        }
    }

    /// The `hooks` section tTerm adds, for the user to review.
    pub(super) fn preview(&self) -> Result<Object, String> {
        let mut hooks = Object::new();
        for (event, state) in &self.events {
            hooks.insert(event.clone(), Json::Array(vec![self.entry(state)?]));
        }
        let mut root = Object::new();
        if self.include_version {
            root.insert(
                "version".to_string(),
                Json::Number(serde_json::Number::from(1)),
            );
        }
        root.insert(self.root_key.clone(), Json::Object(hooks));
        Ok(root)
    }

    fn entries(&self) -> Result<Vec<(String, String, Json)>, String> {
        self.events
            .iter()
            .map(|(event, state)| Ok((event.clone(), state.clone(), self.entry(state)?)))
            .collect()
    }

    fn is_ours(&self, entry: &Json) -> bool {
        match self.schema {
            JsonHookSchema::NestedGroups => {
                group_handlers(entry).is_some_and(|handlers| handlers.iter().any(is_our_handler))
            }
            JsonHookSchema::FlatCommands => is_our_handler(entry),
        }
    }

    pub(super) fn state(&self, settings: &Object) -> Result<IntegrationState, String> {
        let Some(Json::Object(hooks)) = settings.get(&self.root_key) else {
            return Ok(IntegrationState::NotInstalled);
        };
        let mut found: Vec<(&str, &Json)> = Vec::new();
        for (event, entries) in hooks {
            let Json::Array(entries) = entries else {
                continue;
            };
            for entry in entries {
                if self.is_ours(entry) {
                    found.push((event, entry));
                }
            }
        }
        if found.is_empty() {
            return Ok(IntegrationState::NotInstalled);
        }
        let expected = self.entries()?;
        let current = found.len() == expected.len()
            && expected.iter().all(|(event, _, entry)| {
                found.iter().any(|(found_event, found_entry)| {
                    *found_event == event.as_str() && *found_entry == entry
                })
            });
        Ok(if current {
            IntegrationState::Installed
        } else {
            IntegrationState::Outdated
        })
    }

    /// Drops our handlers, then the groups, events and `hooks` section they leave
    /// empty. Everything else stays as it was.
    pub(super) fn uninstall(&self, settings: &mut Object) {
        let Some(Json::Object(hooks)) = settings.get_mut(&self.root_key) else {
            return;
        };
        let mut removed = false;
        hooks.retain(|_, entries| {
            let Json::Array(list) = entries else {
                return true;
            };
            let before = list.len();
            match self.schema {
                JsonHookSchema::FlatCommands => {
                    list.retain(|entry| !is_our_handler(entry));
                }
                JsonHookSchema::NestedGroups => {
                    list.retain_mut(|group| {
                        let Json::Object(group) = group else {
                            return true;
                        };
                        let Some(Json::Array(handlers)) = group.get_mut("hooks") else {
                            return true;
                        };
                        let count = handlers.len();
                        handlers.retain(|handler| !is_our_handler(handler));
                        if handlers.len() == count {
                            return true;
                        }
                        removed = true;
                        !handlers.is_empty()
                    });
                }
            }
            if list.len() != before {
                removed = true;
            }
            // Only our removals shrink the list.
            list.len() == before || !list.is_empty()
        });
        if removed && hooks.is_empty() {
            settings.shift_remove(&self.root_key);
        }
    }

    pub(super) fn install(&self, settings: &mut Object) -> Result<(), String> {
        let entries = self.entries()?;
        if settings
            .get(&self.root_key)
            .is_some_and(|hooks| !matches!(hooks, Json::Object(_)))
        {
            return Err(format!(
                "\"{}\" in {} is not an object",
                self.root_key, self.file
            ));
        }
        if let Some(Json::Object(hooks)) = settings.get(&self.root_key) {
            for (event, _) in &self.events {
                if hooks
                    .get(event)
                    .is_some_and(|entries| !matches!(entries, Json::Array(_)))
                {
                    return Err(format!(
                        "\"{}.{event}\" in {} is not a list",
                        self.root_key, self.file
                    ));
                }
            }
        }
        self.uninstall(settings);
        if self.include_version && !settings.contains_key("version") {
            settings.insert(
                "version".to_string(),
                Json::Number(serde_json::Number::from(1)),
            );
        }
        let hooks = settings
            .entry(self.root_key.clone())
            .or_insert_with(|| Json::Object(Object::new()));
        let Json::Object(hooks) = hooks else {
            return Err(format!(
                "\"{}\" in {} is not an object",
                self.root_key, self.file
            ));
        };
        for (event, _, entry) in entries {
            let entries = hooks
                .entry(event)
                .or_insert_with(|| Json::Array(Vec::new()));
            if let Json::Array(entries) = entries {
                entries.push(entry);
            }
        }
        Ok(())
    }
}

fn is_our_command(command: &str) -> bool {
    command.contains(REPORT_MARKER) || command.contains(REPORT_ARG)
}

fn is_our_handler(handler: &Json) -> bool {
    match handler {
        Json::Object(handler) => {
            handler
                .get("command")
                .and_then(Json::as_str)
                .is_some_and(is_our_command)
                || handler
                    .get("commandWindows")
                    .and_then(Json::as_str)
                    .is_some_and(is_our_command)
        }
        _ => false,
    }
}

fn group_handlers(group: &Json) -> Option<&Vec<Json>> {
    match group {
        Json::Object(group) => match group.get("hooks") {
            Some(Json::Array(handlers)) => Some(handlers),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests;
