//! The Connection settings page: connection recovery, predictive echo, SSH
//! shell integration, the jump-host notice, sudo autofill and the server
//! monitor.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button and keeps no draft of its own; the numeric
//! fields and the sudo prompt patterns commit on Enter or blur instead of every
//! keystroke. A write in flight keeps the route open
//! ([`ConnectionSetting::can_close`]) and disables the controls until it
//! reports back. A failed write shows the writer's message and leaves the saved
//! values alone, because the configuration snapshot only changes after the
//! strict config file accepted the edit.

#[cfg(test)]
use gpui_kit::Focusable as _;
use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, Stateful, Subscription, Task, Window, div, px,
};
use tterm_core::config::AppConfig;
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::config::monitor_metrics::{MonitorMetricId, normalize_monitor_visible_metrics};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

mod monitor_metrics;
mod numeric;
mod recording;
mod sudo_patterns;
mod view;

#[cfg(test)]
mod tests;

use crate::config_state::ConfigState;
use crate::locale::Locale;
use numeric::{NumericFieldId, NumericInputs};

/// The page and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-connection";
pub(crate) const ERROR_ID: &str = "settings-connection-error";
pub(crate) const RECOVERY_SECTION_ID: &str = "settings-connection-recovery";
pub(crate) const RECONNECT_SWITCH_ID: &str = "settings-connection-reconnect-switch";
pub(crate) const TYPING_SECTION_ID: &str = "settings-connection-typing";
pub(crate) const PREDICTIVE_ECHO_AUTO_ID: &str = "settings-connection-echo-auto";
pub(crate) const PREDICTIVE_ECHO_ALWAYS_ID: &str = "settings-connection-echo-always";
pub(crate) const PREDICTIVE_ECHO_OFF_ID: &str = "settings-connection-echo-off";
pub(crate) const SHELL_INTEGRATION_SECTION_ID: &str = "settings-connection-shell-integration";
pub(crate) const SSH_SHELL_INTEGRATION_SWITCH_ID: &str =
    "settings-connection-ssh-shell-integration-switch";
pub(crate) const JUMP_HOST_SECTION_ID: &str = "settings-connection-jump-hosts";
pub(crate) const SHOW_JUMP_HOST_SWITCH_ID: &str = "settings-connection-show-jump-host-switch";
pub(crate) const SUDO_SECTION_ID: &str = "settings-connection-sudo";
pub(crate) const PASSWORD_FEEDBACK_SWITCH_ID: &str = "settings-connection-password-feedback-switch";
pub(crate) const MONITOR_SECTION_ID: &str = "settings-connection-monitor";
/// The rows of the cards, so a test can find a row without its switch.
pub(crate) const RECONNECT_ROW_ID: &str = "settings-connection-reconnect-row";
pub(crate) const ATTEMPTS_ROW_ID: &str = "settings-connection-attempts-row";
pub(crate) const ECHO_ROW_ID: &str = "settings-connection-echo-row";
pub(crate) const ECHO_THRESHOLD_ROW_ID: &str = "settings-connection-echo-threshold-row";
pub(crate) const SSH_SHELL_ROW_ID: &str = "settings-connection-ssh-shell-row";
pub(crate) const SHOW_JUMP_HOST_ROW_ID: &str = "settings-connection-show-jump-host-row";
pub(crate) const PASSWORD_FEEDBACK_ROW_ID: &str = "settings-connection-password-feedback-row";
pub(crate) const MONITOR_INTERVAL_ROW_ID: &str = "settings-connection-monitor-interval-row";
pub(crate) const MONITOR_METRICS_ROW_ID: &str = "settings-connection-monitor-metrics-row";

/// The page's cards, in the order they render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectionSection {
    Recovery,
    Typing,
    ShellIntegration,
    JumpHosts,
    Sudo,
    Monitor,
}

/// Every card in render order, so a search result and the scroll share one
/// order instead of a literal child index.
pub(crate) const CONNECTION_SECTIONS: [ConnectionSection; 6] = [
    ConnectionSection::Recovery,
    ConnectionSection::Typing,
    ConnectionSection::ShellIntegration,
    ConnectionSection::JumpHosts,
    ConnectionSection::Sudo,
    ConnectionSection::Monitor,
];

impl ConnectionSection {
    /// The position of the card in the page, which fixes where a search result
    /// scrolls to.
    pub(crate) fn index(self) -> usize {
        CONNECTION_SECTIONS
            .iter()
            .position(|section| *section == self)
            .unwrap_or_default()
    }
}

/// How typing at a remote shell shows before its echo comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PredictiveEchoMode {
    /// Show typing once the measured round trip passes the threshold.
    Auto,
    /// Show typing whatever the round trip is.
    Always,
    /// Wait for the server's echo.
    Off,
}

impl PredictiveEchoMode {
    /// The mode the stored value means; anything else falls back to the
    /// default the page shows an active choice for.
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "always" => Self::Always,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }

    /// The value the edit stores.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Off => "off",
        }
    }

    /// The label the choice button shows.
    fn label_key(self) -> TranslationKey {
        match self {
            Self::Auto => keys::CONNECTION_PREDICTIVE_ECHO_AUTO,
            Self::Always => keys::CONNECTION_PREDICTIVE_ECHO_ALWAYS,
            Self::Off => keys::CONNECTION_PREDICTIVE_ECHO_OFF,
        }
    }

    /// The debug selector of the choice button.
    fn selector(self) -> &'static str {
        match self {
            Self::Auto => PREDICTIVE_ECHO_AUTO_ID,
            Self::Always => PREDICTIVE_ECHO_ALWAYS_ID,
            Self::Off => PREDICTIVE_ECHO_OFF_ID,
        }
    }
}

/// The saved choices the page renders, read once per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConnectionValues {
    /// Whether a dropped SSH session is re-established automatically.
    pub(crate) reconnect_enabled: bool,
    /// How many automatic reconnect attempts a dropped session may make.
    pub(crate) reconnect_max_attempts: u32,
    /// When typing shows before its echo.
    pub(crate) predictive_echo: PredictiveEchoMode,
    /// In automatic mode, the round trip above which typing shows at once.
    pub(crate) predictive_echo_threshold_ms: u16,
    /// Whether SSH sessions start with tTerm's shell integration.
    pub(crate) ssh_shell_integration: bool,
    /// Whether a ready session through jump hosts shows its route.
    pub(crate) show_jump_host_connection_info: bool,
    /// Whether a password prompt shows a mark per typed character.
    pub(crate) password_feedback: bool,
    /// Extra sudo password prompt patterns, one per line.
    pub(crate) sudo_prompt_patterns: Vec<String>,
    /// How often the server monitor samples the host, in seconds.
    pub(crate) monitor_refresh_interval_secs: u16,
    /// The figures the monitor bar shows, in their order.
    pub(crate) monitor_visible_metrics: Vec<MonitorMetricId>,
}

impl From<&AppConfig> for ConnectionValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            reconnect_enabled: config.reconnect_enabled,
            reconnect_max_attempts: config.reconnect_max_attempts,
            predictive_echo: PredictiveEchoMode::parse(&config.predictive_echo),
            predictive_echo_threshold_ms: config.predictive_echo_threshold_ms,
            ssh_shell_integration: config.ssh_shell_integration,
            show_jump_host_connection_info: config.show_jump_host_connection_info,
            password_feedback: config.password_feedback,
            sudo_prompt_patterns: config.sudo_prompt_patterns.clone(),
            monitor_refresh_interval_secs: config.monitor_refresh_interval_secs,
            monitor_visible_metrics: normalize_monitor_visible_metrics(Some(
                &config.monitor_visible_metrics,
            )),
        }
    }
}

/// The Connection preferences, saved one change at a time.
pub(crate) struct ConnectionSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    saving: bool,
    pending_retention: Option<i64>,
    error: Option<String>,
    open: bool,
    /// One focus stop per card, so a search result lands on the card it names.
    recovery_focus: FocusHandle,
    typing_focus: FocusHandle,
    shell_integration_focus: FocusHandle,
    jump_host_focus: FocusHandle,
    sudo_focus: FocusHandle,
    monitor_focus: FocusHandle,
    /// The numeric fields, created on the first render because a text field
    /// needs a window.
    numeric: Option<NumericInputs>,
    /// The sudo prompt pattern field, created when the row is first expanded.
    patterns_input: Option<Entity<TextareaState>>,
    /// The prompt patterns the field last showed.
    patterns_synced: Vec<String>,
    patterns_expanded: bool,
    input_events: Vec<Subscription>,
}

impl ConnectionSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// Both entities are observed, so a change another surface wrote — a config
    /// reload, a language switch, the jump-host dialog's "do not show again" —
    /// repaints every control without the page keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_global::<crate::server_monitor::archive::Recording>(|page, cx| {
            page.pending_retention = None;
            cx.notify();
        })
        .detach();
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            config,
            locale,
            theme,
            saving: false,
            pending_retention: None,
            error: None,
            open: false,
            recovery_focus: cx.focus_handle(),
            typing_focus: cx.focus_handle(),
            shell_integration_focus: cx.focus_handle(),
            jump_host_focus: cx.focus_handle(),
            sudo_focus: cx.focus_handle(),
            monitor_focus: cx.focus_handle(),
            numeric: None,
            patterns_input: None,
            patterns_synced: Vec::new(),
            patterns_expanded: false,
            input_events: Vec::new(),
        }
    }

    /// Replaces the interface palette without touching a write in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the page for this settings visit with the saved values.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        self.patterns_expanded = false;
        self.patterns_synced = self.values(cx).sudo_prompt_patterns;
        cx.notify();
    }

    /// Hides the page. A write in flight keeps the route open instead, because
    /// closing it would hide the writer's answer from the user.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.is_open() {
            return true;
        }
        if self.saving {
            return false;
        }
        self.open = false;
        self.pending_retention = None;
        self.error = None;
        self.numeric = None;
        self.patterns_input = None;
        self.patterns_synced.clear();
        self.patterns_expanded = false;
        self.input_events.clear();
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self) -> bool {
        !self.saving
    }

    /// Whether the page was opened for this settings visit.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Saves one Connection settings edit through the shared save path.
    pub(crate) fn save_edit(&mut self, edit: ConnectionSettingsEdit, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_connection_settings(edit, cx));
        self.await_save(task, cx);
    }

    /// Focuses the control a settings search result names.
    ///
    /// A section title lands on that card's first control, so the result always
    /// opens where the user can act on it. Returns the card to scroll to, or
    /// `None` when the title names nothing on this page.
    pub(crate) fn focus_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let targets = [
            (keys::CONNECTION_RECONNECT, ConnectionSection::Recovery),
            (keys::CONNECTION_AUTO_RECONNECT, ConnectionSection::Recovery),
            (keys::CONNECTION_MAX_ATTEMPTS, ConnectionSection::Recovery),
            (keys::CONNECTION_TYPING, ConnectionSection::Typing),
            (keys::CONNECTION_PREDICTIVE_ECHO, ConnectionSection::Typing),
            (
                keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD,
                ConnectionSection::Typing,
            ),
            (
                keys::CONNECTION_SHELL_INTEGRATION,
                ConnectionSection::ShellIntegration,
            ),
            (
                keys::CONNECTION_SSH_SHELL_INTEGRATION,
                ConnectionSection::ShellIntegration,
            ),
            (keys::CONNECTION_JUMP_HOST, ConnectionSection::JumpHosts),
            (
                keys::CONNECTION_SHOW_JUMP_HOST,
                ConnectionSection::JumpHosts,
            ),
            (keys::CONNECTION_SUDO_AUTOFILL, ConnectionSection::Sudo),
            (keys::CONNECTION_PASSWORD_FEEDBACK, ConnectionSection::Sudo),
            (keys::CONNECTION_SUDO_PATTERNS, ConnectionSection::Sudo),
            (keys::CONNECTION_MONITOR, ConnectionSection::Monitor),
            (
                keys::CONNECTION_MONITOR_INTERVAL,
                ConnectionSection::Monitor,
            ),
            (keys::CONNECTION_MONITOR_METRICS, ConnectionSection::Monitor),
        ];
        let found = targets
            .into_iter()
            .find(|(key, _)| self.text(cx, *key) == title);
        let (key, section) = found?;
        let numeric = if key == keys::CONNECTION_MAX_ATTEMPTS {
            Some(NumericFieldId::ReconnectMaxAttempts)
        } else if key == keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD {
            Some(NumericFieldId::PredictiveEchoThreshold)
        } else if key == keys::CONNECTION_MONITOR_INTERVAL {
            Some(NumericFieldId::MonitorRefreshInterval)
        } else {
            None
        };
        if let Some(field) = numeric {
            self.ensure_fields(window, cx);
            if let Some(input) = self.numeric.as_ref().map(|fields| fields.input(field)) {
                input.update(cx, |state, cx| {
                    state.focus(window, cx);
                    state.select_all(window, cx);
                });
                return Some(section.index());
            }
        }
        if key == keys::CONNECTION_SUDO_PATTERNS {
            self.patterns_expanded = true;
            self.ensure_patterns_input(window, cx);
            if let Some(input) = &self.patterns_input {
                input.update(cx, |state, cx| state.focus(window, cx));
                return Some(section.index());
            }
        }
        self.focus_for(section).focus(window, cx);
        Some(section.index())
    }

    /// The focus stop of one card.
    pub(crate) fn focus_for(&self, section: ConnectionSection) -> FocusHandle {
        match section {
            ConnectionSection::Recovery => self.recovery_focus.clone(),
            ConnectionSection::Typing => self.typing_focus.clone(),
            ConnectionSection::ShellIntegration => self.shell_integration_focus.clone(),
            ConnectionSection::JumpHosts => self.jump_host_focus.clone(),
            ConnectionSection::Sudo => self.sudo_focus.clone(),
            ConnectionSection::Monitor => self.monitor_focus.clone(),
        }
    }

    /// Renders every Connection preference as one stack of cards.
    pub(crate) fn section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        self.ensure_fields(window, cx);
        if let Some(fields) = self.numeric.as_mut() {
            fields.sync(&values, window, cx);
        }
        sudo_patterns::sync_field(self, &values, window, cx);
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            let typography = self.typography(cx);
            section = section.child(view::error_banner(self.theme, typography, &error));
        }
        section
            .child(self.recovery_section(&values, cx))
            .child(self.typing_section(&values, cx))
            .child(self.shell_integration_section(&values, cx))
            .child(self.jump_host_section(&values, cx))
            .child(self.sudo_section(&values, window, cx))
            .child(self.monitor_section(&values, cx))
    }

    /// The saved values the page renders.
    pub(crate) fn values(&self, cx: &App) -> ConnectionValues {
        ConnectionValues::from(self.config.read(cx).config())
    }

    /// The interface scale the page follows, from the saved configuration.
    pub(crate) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// The catalogue text for one key in the current language.
    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a connection label: {error}");
            key.as_str().to_string()
        })
    }

    /// One translated template with a single interpolated argument.
    pub(crate) fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        let arguments = [(name, value)];
        self.text_arguments(cx, key, &arguments)
    }

    /// One translated template with its named arguments filled in.
    pub(crate) fn text_arguments(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&'static str, ArgumentValue<'_>)],
    ) -> String {
        let request = TranslationRequest::new(key).arguments(arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a connection template: {error}");
                key.as_str().to_string()
            })
    }

    /// One translated template whose `count` argument picks the plural form.
    pub(crate) fn text_count(&self, cx: &App, key: TranslationKey, count: usize) -> String {
        let request = TranslationRequest::new(key).count(count as f64);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a connection count: {error}");
                key.as_str().to_string()
            })
    }

    fn begin_save(&mut self) {
        self.saving = true;
        self.error = None;
    }

    /// Waits for the shared save so the page can show its result and enable the
    /// controls again; [`ConfigState`] publishes the accepted snapshot itself.
    fn await_save(&mut self, task: Task<Result<AppConfig, String>>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = task.await.map(|_| ());
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => self.error = None,
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    /// Creates the numeric fields on the first render and subscribes to their
    /// commits.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.numeric.is_some() {
            return;
        }
        let values = self.values(cx);
        let numeric = NumericInputs::new(&values, window, cx);
        for field in NumericFieldId::ALL {
            let input = numeric.input(field).clone();
            let subscription =
                cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
                    if numeric::commits(event) {
                        this.commit_numeric(field, window, cx);
                    }
                });
            self.input_events.push(subscription);
        }
        self.numeric = Some(numeric);
    }

    /// Commits one numeric field when the user presses Enter or leaves it.
    fn commit_numeric(
        &mut self,
        field: NumericFieldId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let values = self.values(cx);
        let Some(input) = self
            .numeric
            .as_ref()
            .map(|fields| fields.input(field).clone())
        else {
            return;
        };
        let saved = field.saved(&values);
        let draft = input.read(cx).value().to_string();
        if !field.enabled(&values) {
            numeric::write_text(&input, saved.to_string(), window, cx);
            return;
        }
        let Ok(parsed) = draft.trim().parse::<u32>() else {
            numeric::write_text(&input, saved.to_string(), window, cx);
            return;
        };
        let normalized = field.clamp(parsed);
        numeric::write_text(&input, normalized.to_string(), window, cx);
        if normalized == saved {
            return;
        }
        self.save_edit(field.edit(normalized), cx);
    }
}

/// Test access to the page's fields, drafts and pending write.
#[cfg(test)]
impl ConnectionSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// One numeric field's draft text, or `None` before the page rendered.
    pub(crate) fn numeric_text(&self, field: NumericFieldId, cx: &App) -> Option<String> {
        self.numeric
            .as_ref()
            .map(|fields| fields.input(field).read(cx).value().to_string())
    }

    /// Whether one numeric field is disabled by the choice it depends on.
    pub(crate) fn numeric_disabled(&self, field: NumericFieldId, cx: &App) -> bool {
        field.disabled(&self.values(cx))
    }

    /// One numeric field's focus handle, for the search-focus assertions.
    pub(crate) fn numeric_focus(&self, field: NumericFieldId, cx: &App) -> Option<FocusHandle> {
        self.numeric
            .as_ref()
            .map(|fields| fields.input(field).read(cx).focus_handle(cx).clone())
    }

    pub(crate) fn patterns_expanded(&self) -> bool {
        self.patterns_expanded
    }

    pub(crate) fn patterns_text(&self, cx: &App) -> Option<String> {
        self.patterns_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
    }

    /// The first prompt pattern the draft holds that will not compile.
    pub(crate) fn patterns_error(&self, cx: &App) -> Option<String> {
        let text = self.patterns_text(cx)?;
        sudo_patterns::first_invalid(&text)
    }
}
