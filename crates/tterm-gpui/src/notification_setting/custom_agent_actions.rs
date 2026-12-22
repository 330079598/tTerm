//! Adding, editing and deleting custom agents from the Notifications page.
//!
//! Every write goes through [`ConfigState::save_custom_agents`], which
//! validates the whole map and only publishes the new snapshot after the
//! strict config file accepts it. A failed save keeps the draft open with the
//! writer's message so the user can fix it and retry.

use gpui_kit::{Context, Window};

use super::NotificationSetting;
use super::custom_agent_editor::CustomAgentEditorState;

impl NotificationSetting {
    /// Opens a blank editor for a new custom agent.
    pub(crate) fn open_add_custom_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.custom_agent_editor = Some(CustomAgentEditorState::new_blank(window, cx));
        self.error = None;
        cx.notify();
    }

    /// Opens the editor over the saved custom agent whose key is `key`.
    pub(crate) fn open_edit_custom_agent(
        &mut self,
        key: impl AsRef<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let key = key.as_ref();
        let agent = self
            .config
            .read(cx)
            .config()
            .custom_agents
            .get(key)
            .cloned();
        let Some(agent) = agent else {
            return;
        };
        self.custom_agent_editor = Some(CustomAgentEditorState::from_agent(&agent, window, cx));
        self.error = None;
        cx.notify();
    }

    /// Closes the inline editor without writing anything.
    pub(crate) fn close_custom_agent_editor(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.custom_agent_editor = None;
        cx.notify();
    }

    /// Dismisses the inline editor on Escape. Returns whether an editor was
    /// open, and keeps it open while a save is in flight so Settings does not
    /// close mid-save.
    pub(crate) fn dismiss_custom_agent_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.custom_agent_editor.is_none() {
            return false;
        }
        if !self.saving {
            self.close_custom_agent_editor(cx);
        }
        true
    }

    /// Validates the draft and saves it as one custom-agent map edit.
    pub(crate) fn save_custom_agent_editor(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(editor) = self.custom_agent_editor.as_ref() else {
            return;
        };
        let agent = match editor.build_custom_agent(cx) {
            Ok(agent) => agent,
            Err(message) => {
                self.set_editor_error(message);
                cx.notify();
                return;
            }
        };
        let adding = editor.editing_key.is_none();
        let mut agents = self.config.read(cx).config().custom_agents.clone();
        if adding && agents.contains_key(&agent.id) {
            self.set_editor_error(format!("The agent id '{}' is already in use.", agent.id));
            cx.notify();
            return;
        }
        agents.insert(agent.id.clone(), agent);
        self.saving = true;
        if let Some(editor) = self.custom_agent_editor.as_mut() {
            editor.error = None;
        }
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_custom_agents(agents, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        this.custom_agent_editor = None;
                        this.refresh_agents(cx);
                    }
                    Err(message) => this.set_editor_error(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Deletes one custom agent from the saved map.
    pub(crate) fn delete_custom_agent(&mut self, key: impl AsRef<str>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let key = key.as_ref().to_string();
        let mut agents = self.config.read(cx).config().custom_agents.clone();
        if agents.remove(&key).is_none() {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_custom_agents(agents, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        let editing_deleted =
                            this.custom_agent_editor.as_ref().is_some_and(|editor| {
                                editor.editing_key.as_deref() == Some(key.as_str())
                            });
                        if editing_deleted {
                            this.custom_agent_editor = None;
                        }
                        this.refresh_agents(cx);
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_editor_error(&mut self, message: String) {
        if let Some(editor) = self.custom_agent_editor.as_mut() {
            editor.error = Some(message);
        }
    }
}
