//! The Notifications settings page: what is announced, the sound, the in-app
//! toasts, the bell and the hooks each AI agent gets.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button. A write in flight keeps the route open
//! ([`NotificationSetting::can_close`]) and disables the controls until it
//! reports back. A failed write shows the writer's message and leaves the saved
//! values alone, because the configuration snapshot only changes after the
//! strict config file accepted the edit.
//!
//! The OS and the agents are reached through [`NotificationBackend`] and
//! [`AgentIntegrationBackend`], so a test runs the whole page against fakes and
//! never shows a real notification or rewrites a real agent's config.

pub(crate) mod agent_row;
mod agent_section;
mod backend;
mod layout;
mod sound_row;
mod values;
mod view;

#[cfg(test)]
mod tests;

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{
    App, Context, Entity, FocusHandle, Subscription, Window, component::input::InputState,
};
use tterm_core::agent_integration::{Agent, AgentIntegrationStatus};
use tterm_core::config::limits::{NOTIFICATION_SOUND_NAMES, NOTIFY_COMMAND_MIN_SECS_RANGE};
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::notification::{NotificationPermission, NotificationRequest};
use tterm_core::services::AppServices;
use tterm_core::terminal_notifications::{LocalShellMarkConfig, local_shells_mark_commands};
use tterm_ui::tokens::theme::Theme;

use crate::config_state::ConfigState;
use crate::locale::Locale;

use self::agent_section::AgentIntegrationSection;
use self::backend::{
    AgentIntegrationBackend, LiveAgentIntegrationBackend, LiveNotificationBackend,
    NotificationBackend, OfflineNotificationBackend, OpenTerminalSettings,
};
use self::sound_row::NotificationSoundRow;
use self::values::{CUSTOM_SOUND, NotificationValues, is_system_sound, platform};

/// The whole page, its cards and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-notifications";
pub(crate) const ERROR_ID: &str = "settings-notifications-error";
pub(crate) const NOTIFICATIONS_CARD_ID: &str = "settings-notifications-card";
pub(crate) const ENABLED_SWITCH_ID: &str = "settings-notifications-enabled";
pub(crate) const TOAST_MAX_ROW_ID: &str = "settings-notifications-toast-max-row";
pub(crate) const TEST_ROW_ID: &str = "settings-notifications-test";
pub(crate) const TEST_BUTTON_ID: &str = "settings-notifications-test-button";
pub(crate) const PERMISSION_ALERT_ID: &str = "settings-notifications-permission-alert";
pub(crate) const EVENTS_CARD_ID: &str = "settings-notifications-events";
pub(crate) const COMMAND_FINISHED_SWITCH_ID: &str = "settings-notifications-command-finished";
pub(crate) const COMMAND_MIN_SECS_INPUT_ID: &str = "settings-notifications-command-min-secs";
pub(crate) const LOCAL_SHELLS_HINT_ID: &str = "settings-notifications-local-shells-hint";
pub(crate) const OPEN_TERMINAL_SETTINGS_ID: &str = "settings-notifications-open-terminal-settings";
pub(crate) const TERMINAL_REQUESTS_SWITCH_ID: &str = "settings-notifications-terminal-requests";
pub(crate) const BELL_CARD_ID: &str = "settings-notifications-bell";
pub(crate) const BELL_STYLE_ROW_ID: &str = "settings-notifications-bell-style-row";
pub(crate) const BELL_NOTIFY_SWITCH_ID: &str = "settings-notifications-bell-notify";

/// The value the sound selector stores for the system's own notification sound.
const SYSTEM_SOUND: &str = "system";

const BACKEND_STOPPED: &str = "The notification backend stopped before it reported a result.";

/// The Notifications preferences, saved one change at a time.
pub(crate) struct NotificationSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    notifications: Arc<dyn NotificationBackend>,
    agents: Arc<dyn AgentIntegrationBackend>,
    runtime: tokio::runtime::Handle,
    /// The OS permission, once it has been read.
    permission: Option<NotificationPermission>,
    agent_statuses: Vec<AgentIntegrationStatus>,
    /// The agent key whose install or removal is in flight.
    busy_agent: Option<String>,
    /// The agent key whose "what is added" panel is open.
    expanded_agent: Option<String>,
    saving: bool,
    error: Option<String>,
    open: bool,
    on_open_terminal_settings: Option<OpenTerminalSettings>,
    sound_row: NotificationSoundRow,
    agent_section: AgentIntegrationSection,
    /// The finished-command threshold field, created on the first render
    /// because a text field needs a window.
    min_secs_input: Option<Entity<InputState>>,
    /// The threshold the field last showed, so an external change can be told
    /// from a draft the user is still typing.
    synced_min_secs: u16,
    _min_secs_events: Option<Subscription>,
    enabled_focus: FocusHandle,
    toast_max_focus: FocusHandle,
    test_focus: FocusHandle,
    command_finished_focus: FocusHandle,
    terminal_requests_focus: FocusHandle,
    bell_style_focus: FocusHandle,
    bell_notify_focus: FocusHandle,
}

impl NotificationSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// `services` supplies the live OS and agent backends; without them the
    /// page still renders and refuses the actions it cannot perform.
    pub fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        match services {
            Some(services) => Self::with_backends(
                config,
                locale,
                theme,
                Arc::new(LiveNotificationBackend::new(&services)),
                Arc::new(LiveAgentIntegrationBackend),
                cx,
            ),
            None => Self::with_backends(
                config,
                locale,
                theme,
                Arc::new(OfflineNotificationBackend),
                Arc::new(OfflineNotificationBackend),
                cx,
            ),
        }
    }

    /// Creates the page with the OS and agent backends a caller supplies.
    pub fn with_backends(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        notifications: Arc<dyn NotificationBackend>,
        agents: Arc<dyn AgentIntegrationBackend>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        let runtime = config.read(cx).runtime().clone();
        let synced_min_secs = config.read(cx).config().notify_command_min_secs;
        Self {
            config,
            locale,
            theme,
            notifications,
            agents,
            runtime,
            permission: None,
            agent_statuses: Vec::new(),
            busy_agent: None,
            expanded_agent: None,
            saving: false,
            error: None,
            open: false,
            on_open_terminal_settings: None,
            sound_row: NotificationSoundRow::new(cx),
            agent_section: AgentIntegrationSection::new(cx),
            min_secs_input: None,
            synced_min_secs,
            _min_secs_events: None,
            enabled_focus: cx.focus_handle(),
            toast_max_focus: cx.focus_handle(),
            test_focus: cx.focus_handle(),
            command_finished_focus: cx.focus_handle(),
            terminal_requests_focus: cx.focus_handle(),
            bell_style_focus: cx.focus_handle(),
            bell_notify_focus: cx.focus_handle(),
        }
    }

    /// Registers the callback the finished-command hint's link runs.
    pub fn set_open_terminal_settings(&mut self, callback: OpenTerminalSettings) {
        self.on_open_terminal_settings = Some(callback);
    }

    /// Replaces the interface palette without touching a write in flight.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the page for this settings visit.
    pub fn open_page(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        self.error = None;
        self.refresh_on_open(cx);
        cx.notify();
    }

    /// Reads the permission and every agent's status again, because either may
    /// have changed while the page was hidden.
    pub fn refresh_on_open(&mut self, cx: &mut Context<Self>) {
        self.synced_min_secs = self.config.read(cx).config().notify_command_min_secs;
        self.refresh_permission(cx);
        self.refresh_agents(cx);
    }

    /// Hides the page. A write in flight keeps the route open instead, because
    /// closing it would hide the writer's answer from the user.
    pub fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.saving || self.busy_agent.is_some() {
            return false;
        }
        self.open = false;
        self.error = None;
        self.min_secs_input = None;
        self._min_secs_events = None;
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub fn can_close(&self) -> bool {
        !self.saving && self.busy_agent.is_none()
    }

    /// Whether a write the page started is still in flight.
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    /// The agent key whose install or removal is in flight.
    pub(crate) fn busy_agent(&self) -> Option<&str> {
        self.busy_agent.as_deref()
    }

    /// The agent key whose "what is added" panel is open.
    pub(crate) fn expanded_agent(&self) -> Option<&str> {
        self.expanded_agent.as_deref()
    }

    /// Every agent's status, in the order the backend reported them.
    pub(crate) fn statuses(&self) -> &[AgentIntegrationStatus] {
        &self.agent_statuses
    }

    /// Focuses the control a settings search result names.
    ///
    /// A section title lands on that section's first control, so the result
    /// always opens where the user can act on it. Returns whether the title
    /// named a control on this page.
    pub fn focus_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let targets = [
            (keys::notifications::TITLE, &self.enabled_focus),
            (keys::notifications::ENABLED, &self.enabled_focus),
            (keys::notifications::SOUND, &self.sound_row.focus),
            (
                keys::notifications::TOAST_MAX_VISIBLE,
                &self.toast_max_focus,
            ),
            (keys::notifications::EVENTS, &self.command_finished_focus),
            (
                keys::notifications::COMMAND_FINISHED_SETTING,
                &self.command_finished_focus,
            ),
            (
                keys::notifications::TERMINAL_REQUESTS,
                &self.terminal_requests_focus,
            ),
            (
                keys::notifications::AGENTS_TITLE,
                &self.agent_section.waiting_focus,
            ),
            (
                keys::notifications::AGENTS_NOTIFY_WAITING,
                &self.agent_section.waiting_focus,
            ),
            (
                keys::notifications::AGENTS_NOTIFY_DONE,
                &self.agent_section.done_focus,
            ),
            (keys::notifications::BELL_SECTION, &self.bell_style_focus),
            (keys::notifications::BELL_STYLE, &self.bell_style_focus),
            (keys::notifications::BELL_NOTIFY, &self.bell_notify_focus),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Saves one field of the page through the shared configuration write.
    pub(crate) fn save_edit(&mut self, edit: NotificationSettingsEdit, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let reread_agents = edit.agent_config_dirs.is_some();
        let task = self
            .config
            .update(cx, |config, cx| config.save_notification_settings(edit, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(_) => {
                        if reread_agents {
                            this.refresh_agents(cx);
                        }
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the OS permission again, which macOS only grants after the first
    /// notification and the user may change in System Settings at any time.
    pub(crate) fn refresh_permission(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.notifications);
        self.run_backend(
            cx,
            async move { backend.permission().await },
            |this, result, cx| {
                this.permission = result.ok();
                cx.notify();
            },
        );
    }

    /// Reads every agent's status again; the settings file or the agent's own
    /// config may have been edited since the page opened.
    pub(crate) fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.agents);
        self.run_backend(
            cx,
            async move { backend.statuses().await },
            |this, result, cx| {
                match result {
                    Ok(statuses) => this.agent_statuses = statuses,
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            },
        );
    }

    /// Shows the test notification and reads the permission again afterwards,
    /// because macOS asks for it on the first one.
    pub(crate) fn send_test(&mut self, cx: &mut Context<Self>) {
        let title = self.text(cx, keys::notifications::TEST_TITLE);
        let body = self.text(cx, keys::notifications::TEST_BODY);
        let failed = self.text(cx, keys::notifications::TEST_FAILED);
        let backend = Arc::clone(&self.notifications);
        let request = NotificationRequest {
            title,
            subtitle: None,
            body,
            tab_id: None,
            sound: false,
        };
        self.error = None;
        self.run_backend(
            cx,
            async move { backend.show(request).await },
            move |this, result, cx| {
                match result {
                    Ok(()) => this.refresh_permission(cx),
                    Err(message) => this.error = Some(format!("{failed}: {message}")),
                }
                cx.notify();
            },
        );
    }

    /// Plays the sound the saved choice selects, which is what the preview
    /// button asks for.
    pub(crate) fn preview_sound(&mut self, cx: &mut Context<Self>) {
        let name = self.config.read(cx).config().notify_sound_name.clone();
        self.play_sound(name, cx);
    }

    /// Plays `name` through the backend. Only the operating system can play its
    /// own notification sound, so that choice is silent here.
    fn play_sound(&mut self, name: String, cx: &mut Context<Self>) {
        if name == SYSTEM_SOUND {
            return;
        }
        let backend = Arc::clone(&self.notifications);
        self.run_backend(
            cx,
            async move {
                if name == CUSTOM_SOUND {
                    backend.play_custom().await
                } else {
                    backend.play_builtin(name).await
                }
            },
            |this, result, cx| {
                if let Err(message) = result {
                    this.error = Some(message);
                }
                cx.notify();
            },
        );
    }

    /// Asks for an audio file, copies it in and saves it as the sound.
    pub(crate) fn pick_sound_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.text(cx, keys::notifications::SOUND_FILES);
        let receiver = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update(cx, |this, cx| this.import_sound(selected, cx));
        })
        .detach();
    }

    /// Copies a picked file in and saves it, or does nothing when the dialog
    /// was cancelled.
    pub(crate) fn import_sound(&mut self, selected: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(path) = selected else {
            return;
        };
        let backend = Arc::clone(&self.notifications);
        let failed = self.text(cx, keys::notifications::SOUND_FILE_FAILED);
        self.error = None;
        self.run_backend(
            cx,
            async move { backend.import_sound(path).await },
            move |this, result, cx| match result {
                Ok(name) => this.save_edit(
                    NotificationSettingsEdit {
                        notify_sound_name: Some(CUSTOM_SOUND.to_string()),
                        notify_sound_file: Some(name),
                        ..NotificationSettingsEdit::default()
                    },
                    cx,
                ),
                Err(message) => {
                    this.error = Some(format!("{failed}: {message}"));
                    cx.notify();
                }
            },
        );
    }

    /// Chooses a sound, asking for the file first when the choice is a custom
    /// one that has none yet, and previews it.
    pub(crate) fn choose_sound(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !NOTIFICATION_SOUND_NAMES.contains(&name.as_str()) {
            return;
        }
        let needs_file = name == CUSTOM_SOUND
            && self
                .config
                .read(cx)
                .config()
                .notify_sound_file
                .trim()
                .is_empty();
        if needs_file {
            self.pick_sound_file(window, cx);
            return;
        }
        self.save_edit(
            NotificationSettingsEdit {
                notify_sound_name: Some(name.clone()),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
        self.play_sound(name, cx);
    }

    /// Saves the finished-command threshold the field commits.
    pub(crate) fn commit_min_secs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(input) = self.min_secs_input.clone() else {
            return;
        };
        let saved = self.config.read(cx).config().notify_command_min_secs;
        let draft = input.read(cx).value().to_string();
        let range = NOTIFY_COMMAND_MIN_SECS_RANGE;
        let normalized = match draft.trim().parse::<u16>() {
            Ok(value) => value.clamp(*range.start(), *range.end()),
            // Text that is not a number restores the saved value and writes
            // nothing, the way the reference field does.
            Err(_) => saved,
        };
        input.update(cx, |state, cx| {
            state.set_value(normalized.to_string(), window, cx);
        });
        // The field keeps following the saved value, so a render between this
        // commit and the write must not restore the value being replaced.
        if normalized == saved {
            return;
        }
        self.save_edit(
            NotificationSettingsEdit {
                notify_command_min_secs: Some(normalized),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    /// Runs the callback the finished-command hint's link registered.
    pub(crate) fn open_terminal_settings(&self, window: &mut Window, cx: &mut App) {
        if let Some(callback) = &self.on_open_terminal_settings {
            callback(window, cx);
        }
    }

    /// Installs or removes one agent's hooks.
    pub(crate) fn change_agent(&mut self, agent: Agent, install: bool, cx: &mut Context<Self>) {
        if self.busy_agent.is_some() {
            return;
        }
        self.busy_agent = Some(agent.key().to_string());
        self.error = None;
        cx.notify();
        let backend = Arc::clone(&self.agents);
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
            async move { backend.change(agent, install).await },
            move |this, result, cx| {
                this.busy_agent = None;
                match result {
                    Ok(status) => match this
                        .agent_statuses
                        .iter_mut()
                        .find(|existing| existing.agent == status.agent)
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
        agent: Agent,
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
            let _ = this.update(cx, |this, cx| this.set_agent_dir(agent, selected, cx));
        })
        .detach();
    }

    /// Saves the directory a picker returned for one agent.
    fn set_agent_dir(&mut self, agent: Agent, selected: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(path) = selected else {
            return;
        };
        let mut dirs = self.config.read(cx).config().agent_config_dirs.clone();
        dirs.insert(agent.key().to_string(), path.to_string_lossy().into_owned());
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
    pub(crate) fn reset_agent_dir(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let mut dirs = self.config.read(cx).config().agent_config_dirs.clone();
        if dirs.remove(agent.key()).is_none() {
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
    pub(crate) fn toggle_agent_preview(&mut self, agent: Agent, cx: &mut Context<Self>) {
        let key = agent.key().to_string();
        self.expanded_agent = if self.expanded_agent.as_deref() == Some(key.as_str()) {
            None
        } else {
            Some(key)
        };
        cx.notify();
    }

    /// Runs a backend future on the shared runtime and hands its result back on
    /// the UI thread.
    fn run_backend<T, F>(
        &self,
        cx: &mut Context<Self>,
        work: F,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = result_tx.send(work.await);
        });
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(BACKEND_STOPPED.to_string()));
            let _ = this.update(cx, |this, cx| done(this, result, cx));
        })
        .detach();
    }

    pub(crate) fn values(&self, cx: &App) -> NotificationValues {
        NotificationValues::from(self.config.read(cx).config())
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a notifications label: {error}");
            key.as_str().to_string()
        })
    }

    /// A label whose catalogue text fills in the arguments it names.
    pub(crate) fn text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        let request = TranslationRequest::new(key).arguments(arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a notifications label: {error}");
                key.as_str().to_string()
            })
    }

    /// A label whose catalogue text fills in one text argument.
    pub(crate) fn text_with(&self, cx: &App, key: TranslationKey, name: &str) -> String {
        self.text_args(cx, key, &[("name", ArgumentValue::Text(name))])
    }

    /// A counted label, such as "2 toasts".
    pub(crate) fn text_count(&self, cx: &App, key: TranslationKey, count: u8) -> String {
        let request = TranslationRequest::new(key).count(f64::from(count));
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a notifications label: {error}");
                key.as_str().to_string()
            })
    }

    /// Whether local shells mark where their commands start and end, which
    /// decides whether a finished command can be announced at all.
    pub(crate) fn local_shells_mark_commands(&self, cx: &App) -> bool {
        let config = self.config.read(cx).config();
        let marks = LocalShellMarkConfig {
            command_marks: config.command_marks,
            local_unix_shell_integration: config.local_unix_shell_integration,
        };
        local_shells_mark_commands(&marks, platform())
    }
}

/// Test access to the page's state.
#[cfg(test)]
impl NotificationSetting {
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn permission(&self) -> Option<NotificationPermission> {
        self.permission
    }

    pub(crate) fn min_secs_text(&self, cx: &App) -> Option<String> {
        self.min_secs_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
    }

    /// Replaces the OS and agent backends with ones that touch nothing, so a
    /// route test never reads the machine's notifications or agent configs.
    pub(crate) fn use_offline_backends(&mut self, cx: &mut Context<Self>) {
        self.notifications = Arc::new(OfflineNotificationBackend);
        self.agents = Arc::new(OfflineNotificationBackend);
        self.permission = None;
        self.agent_statuses.clear();
        cx.notify();
    }
}
