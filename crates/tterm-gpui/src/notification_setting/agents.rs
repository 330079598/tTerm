//! The Notifications page's agent actions: changing hooks, choosing config
//! folders, expanding the protocol preview and copying a manual agent's
//! snippet.
//!
//! The page delegates every agent operation to its
//! [`super::AgentIntegrationBackend`], passing the user's current custom
//! agent map so built-in and user-defined agents behave the same way.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, Window};
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::keys;

use super::NotificationSetting;

/// How long the Copy button reads "Copied" after a click.
const COPIED_FEEDBACK_MS: u64 = 2_000;

impl NotificationSetting {
    /// The agent key whose protocol snippet was just copied.
    pub(crate) fn copied_agent(&self) -> Option<&str> {
        self.copied_agent.as_deref()
    }

    /// Reads every agent's status again; the settings file or the agent's own
    /// config may have been edited since the page opened.
    pub(crate) fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.agents);
        let custom_agents = self.config.read(cx).config().custom_agents.clone();
        self.run_backend(
            cx,
            async move { backend.statuses(custom_agents).await },
            |this, result, cx| {
                match result {
                    Ok(statuses) => this.agent_statuses = statuses,
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            },
        );
    }

    /// Installs or removes one agent's hooks.
    pub(crate) fn change_agent(&mut self, key: String, install: bool, cx: &mut Context<Self>) {
        if self.busy_agent.is_some() {
            return;
        }
        self.busy_agent = Some(key.clone());
        self.error = None;
        cx.notify();
        let backend = Arc::clone(&self.agents);
        let custom_agents = self.config.read(cx).config().custom_agents.clone();
        let failed = self.text(
            cx,
            if install {
                keys::notifications::AGENTS_INSTALL_FAILED
            } else {
                keys::notifications::AGENTS_UNINSTALL_FAILED
            },
        );
        self.run_backend(
            cx,
            async move { backend.change(key, install, custom_agents).await },
            move |this, result, cx| {
                this.busy_agent = None;
                match result {
                    Ok(status) => match this
                        .agent_statuses
                        .iter_mut()
                        .find(|existing| existing.key == status.key)
                    {
                        Some(existing) => *existing = status,
                        None => this.agent_statuses.push(status),
                    },
                    Err(message) => this.error = Some(format!("{failed}: {message}")),
                }
                cx.notify();
            },
        );
    }

    /// Asks for an agent's config directory and saves it.
    pub(crate) fn choose_agent_dir(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = self.text(cx, keys::notifications::AGENTS_CHOOSE_CONFIG_DIR);
        let receiver = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| this.set_agent_dir(key, selected, cx));
        })
        .detach();
    }

    /// Saves the directory a picker returned for one agent.
    fn set_agent_dir(&mut self, key: String, selected: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(path) = selected else {
            return;
        };
        let mut dirs = self.config.read(cx).config().agent_config_dirs.clone();
        dirs.insert(key, path.to_string_lossy().into_owned());
        self.save_edit(
            NotificationSettingsEdit {
                agent_config_dirs: Some(dirs),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    /// Drops an agent's chosen config directory, which returns it to the
    /// environment variable or the default.
    pub(crate) fn reset_agent_dir(&mut self, key: String, cx: &mut Context<Self>) {
        let mut dirs = self.config.read(cx).config().agent_config_dirs.clone();
        if dirs.remove(&key).is_none() {
            return;
        }
        self.save_edit(
            NotificationSettingsEdit {
                agent_config_dirs: Some(dirs),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    /// Opens or closes one agent's "what is added" panel.
    pub(crate) fn toggle_agent_preview(&mut self, key: String, cx: &mut Context<Self>) {
        self.expanded_agent = if self.expanded_agent.as_deref() == Some(key.as_str()) {
            None
        } else {
            Some(key)
        };
        cx.notify();
    }

    /// Copies a manual agent's protocol snippet and shows the copied label
    /// for a moment.
    pub(crate) fn copy_agent_preview(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.copied_agent = Some(key.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(COPIED_FEEDBACK_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_agent.as_deref() == Some(key.as_str()) {
                    this.copied_agent = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
