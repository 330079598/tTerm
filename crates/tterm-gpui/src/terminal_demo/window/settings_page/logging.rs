//! The Logging settings page: whether sessions are logged, what a log file
//! holds, where the files go and when they are cleaned up.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the page has no Save button of its own. The four text fields commit on
//! Enter or blur instead of every keystroke ([`fields`]), because typing `180`
//! into the file size must not save `1` on the way.
//!
//! Recording input is the one change that asks first: it writes what the user
//! types, including passwords typed at prompts that do not echo. Flipping the
//! switch on only opens the confirmation ([`dialogs`]); nothing is written
//! until the user agrees, and the edit then carries that agreement with it so
//! the config file checks it again. Turning recording off needs no
//! confirmation.
//!
//! The status card reads the running log manager through [`status`], and the
//! directory buttons choose or reveal where the files go. A write in flight
//! keeps the route open ([`LoggingSetting::can_close`]) and disables the
//! controls until the writer reports back ([`actions`]).

use std::sync::Arc;

use gpui_kit::{App, Context, Div, Entity, FocusHandle, Stateful, Subscription, Window};
use tterm_core::events::session_log::TerminalLogStatus;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::session_log::LogContext;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use self::commit::{Commit, commit_for};
use self::fields::{LoggingField, LoggingInputs};
use self::status::{LiveLoggingBackend, LoggingBackend, OfflineLoggingBackend};
use self::values::{LogFormat, LoggingValues};
use crate::config_state::ConfigState;
use crate::locale::Locale;

mod actions;
mod commit;
mod dialogs;
mod fields;
mod rows;
mod status;
#[cfg(test)]
mod tests;
mod text;
mod values;

/// The page root, its write error and the cards the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-logging";
pub(crate) const ERROR_ID: &str = "settings-logging-error";
pub(crate) const ENABLED_ROW_ID: &str = "settings-logging-enabled-row";
pub(crate) const ENABLED_SWITCH_ID: &str = "settings-logging-enabled-switch";
pub(crate) const RECORD_INPUT_ROW_ID: &str = "settings-logging-record-input-row";
pub(crate) const RECORD_INPUT_SWITCH_ID: &str = "settings-logging-record-input-switch";
pub(crate) const SECURITY_NOTICE_ID: &str = "settings-logging-security";
pub(crate) const STORAGE_SECTION_ID: &str = "settings-logging-storage";
pub(crate) const DIRECTORY_ROW_ID: &str = "settings-logging-directory-row";
pub(crate) const DIRECTORY_VALUE_ID: &str = "settings-logging-directory-value";
pub(crate) const CHOOSE_DIRECTORY_ID: &str = "settings-logging-choose-directory";
pub(crate) const OPEN_DIRECTORY_ID: &str = "settings-logging-open-directory";
pub(crate) const FORMAT_ROW_ID: &str = "settings-logging-format-row";
pub(crate) const FORMAT_GROUP_ID: &str = "settings-logging-format-group";
pub(crate) const PLAIN_TIMESTAMPS_ROW_ID: &str = "settings-logging-plain-timestamps-row";
pub(crate) const PLAIN_TIMESTAMPS_SWITCH_ID: &str = "settings-logging-plain-timestamps-switch";
pub(crate) const NAME_ROW_ID: &str = "settings-logging-name-row";
pub(crate) const FILE_SIZE_ROW_ID: &str = "settings-logging-file-size-row";
pub(crate) const COMPRESS_ROW_ID: &str = "settings-logging-compress-row";
pub(crate) const COMPRESS_SWITCH_ID: &str = "settings-logging-compress-switch";
pub(crate) const CLEANUP_SECTION_ID: &str = "settings-logging-cleanup";
pub(crate) const RETENTION_ROW_ID: &str = "settings-logging-retention-row";
pub(crate) const MAX_TOTAL_ROW_ID: &str = "settings-logging-max-total-row";
pub(crate) const STATUS_SECTION_ID: &str = "settings-logging-status";
pub(crate) const STATUS_STATE_ID: &str = "settings-logging-status-state";
pub(crate) const STATUS_SESSIONS_ID: &str = "settings-logging-status-sessions";
pub(crate) const STATUS_DISK_ID: &str = "settings-logging-status-disk";
pub(crate) const STATUS_ERROR_ID: &str = "settings-logging-status-error";
pub(crate) const STATUS_RETRY_ID: &str = "settings-logging-status-retry";
pub(crate) const BROWSE_ROW_ID: &str = "settings-logging-browse-row";
pub(crate) const BROWSE_BUTTON_ID: &str = "settings-logging-browse-button";

/// What the page asks the window that mounts it to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoggingSettingEvent {
    /// The saved-logs row asks for the log library.
    OpenLogLibrary,
}

impl gpui_kit::EventEmitter<LoggingSettingEvent> for LoggingSetting {}

/// The debug selector of one format choice.
pub(crate) fn format_selector(format: LogFormat) -> String {
    format!("settings-logging-format-{}", format.as_str())
}

/// The Logging preferences, saved one change at a time.
pub(crate) struct LoggingSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    /// The running log manager, or the offline backend of a preview window.
    backend: Arc<dyn LoggingBackend>,
    /// The manager a saved edit is applied to; `None` without services.
    log: Option<LogContext>,
    open: bool,
    saving: bool,
    error: Option<String>,
    status: Option<TerminalLogStatus>,
    status_error: Option<String>,
    status_reading: bool,
    /// Whether the input-recording confirmation is showing.
    confirming_record_input: bool,
    /// The message under each field, indexed by [`LoggingField::index`].
    field_errors: [Option<String>; 4],
    /// The text fields, created on the first render because a field needs a
    /// window.
    inputs: Option<LoggingInputs>,
    input_events: Vec<Subscription>,
    root_focus: FocusHandle,
    enabled_focus: FocusHandle,
    record_input_focus: FocusHandle,
    directory_focus: FocusHandle,
    format_focus: FocusHandle,
    plain_timestamps_focus: FocusHandle,
    name_focus: FocusHandle,
    size_focus: FocusHandle,
    compress_focus: FocusHandle,
    retention_focus: FocusHandle,
    max_total_focus: FocusHandle,
    status_focus: FocusHandle,
    browse_focus: FocusHandle,
}

impl LoggingSetting {
    /// Creates the page over the shared configuration and locale.
    ///
    /// The configuration and the locale are observed, so a change another
    /// surface wrote repaints every control without the page keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        let (backend, log) = match services {
            Some(services) => {
                let live = LiveLoggingBackend::new(&services);
                let log = live.log_context();
                (Arc::new(live) as Arc<dyn LoggingBackend>, Some(log))
            }
            None => (
                Arc::new(OfflineLoggingBackend) as Arc<dyn LoggingBackend>,
                None,
            ),
        };
        Self {
            config,
            locale,
            theme,
            backend,
            log,
            open: false,
            saving: false,
            error: None,
            status: None,
            status_error: None,
            status_reading: false,
            confirming_record_input: false,
            field_errors: [None, None, None, None],
            inputs: None,
            input_events: Vec::new(),
            root_focus: cx.focus_handle(),
            enabled_focus: cx.focus_handle(),
            record_input_focus: cx.focus_handle(),
            directory_focus: cx.focus_handle(),
            format_focus: cx.focus_handle(),
            plain_timestamps_focus: cx.focus_handle(),
            name_focus: cx.focus_handle(),
            size_focus: cx.focus_handle(),
            compress_focus: cx.focus_handle(),
            retention_focus: cx.focus_handle(),
            max_total_focus: cx.focus_handle(),
            status_focus: cx.focus_handle(),
            browse_focus: cx.focus_handle(),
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

    /// Shows the page for this settings visit and reads the manager's status.
    ///
    /// Another visit while the page is still open keeps the drafts and the
    /// confirmation, and only reads the status again, because the manager
    /// changes outside the page.
    pub(crate) fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.refresh_status(cx);
            return;
        }
        self.open = true;
        self.error = None;
        self.confirming_record_input = false;
        self.field_errors = [None, None, None, None];
        self.refresh_status(cx);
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
        self.error = None;
        self.status_error = None;
        self.confirming_record_input = false;
        self.field_errors = [None, None, None, None];
        self.inputs = None;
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

    /// Renders every Logging preference as one stack of cards.
    pub(crate) fn section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        self.ensure_fields(window, cx);
        if let Some(inputs) = self.inputs.as_mut() {
            inputs.sync(&values, window, cx);
        }
        rows::section(self, &values, window, cx)
    }

    /// The saved values the page renders.
    pub(crate) fn values(&self, cx: &App) -> LoggingValues {
        LoggingValues::from(self.config.read(cx).config())
    }

    /// The directory the files go to: what the manager reports, or the saved
    /// choice when it reports nothing, which also covers an empty default.
    pub(crate) fn directory(&self, cx: &App) -> String {
        let reported = self
            .status
            .as_ref()
            .map(|status| status.directory.clone())
            .unwrap_or_default();
        if reported.trim().is_empty() {
            self.values(cx).directory
        } else {
            reported
        }
    }

    /// The interface scale the page follows.
    pub(crate) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// Focuses the control a settings search result names. Returns whether the
    /// title is one this page renders.
    pub(crate) fn focus_search_result(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ensure_fields(window, cx);
        const TARGETS: [(TranslationKey, usize); 14] = [
            (keys::logging_settings::ENABLED, 0),
            (keys::logging_settings::RECORD_INPUT, 1),
            (keys::logging_settings::DIRECTORY, 2),
            (keys::logging_settings::FORMAT, 3),
            (keys::logging_settings::PLAIN_TIMESTAMPS, 4),
            (keys::logging_settings::NAME_TEMPLATE, 5),
            (keys::logging_settings::MAX_FILE_SIZE, 6),
            (keys::logging_settings::COMPRESS, 7),
            (keys::logging_settings::RETENTION_DAYS, 8),
            (keys::logging_settings::MAX_TOTAL_SIZE, 9),
            (keys::logging_settings::STATUS, 10),
            (keys::logging_settings::STORAGE, 11),
            (keys::logging_settings::CLEANUP, 12),
            (keys::logging_settings::BROWSE, 13),
        ];
        let Some((_, target)) = TARGETS
            .into_iter()
            .find(|(key, _)| self.text(cx, *key) == title)
        else {
            return false;
        };
        let input = search_field(target).and_then(|field| {
            self.inputs
                .as_ref()
                .map(|inputs| inputs.input(field).clone())
        });
        if let Some(input) = input {
            input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
            return true;
        }
        let focus = match target {
            0 => self.enabled_focus.clone(),
            1 => self.record_input_focus.clone(),
            2 => self.directory_focus.clone(),
            3 => self.format_focus.clone(),
            4 => self.plain_timestamps_focus.clone(),
            7 => self.compress_focus.clone(),
            10 => self.status_focus.clone(),
            13 => self.browse_focus.clone(),
            _ => self.root_focus.clone(),
        };
        focus.focus(window, cx);
        true
    }

    /// Creates the text fields on the first render and subscribes to their
    /// changes and commits.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inputs.is_some() {
            return;
        }
        let values = self.values(cx);
        let inputs = LoggingInputs::new(&values, window, cx);
        for field in LoggingField::ALL {
            let input = inputs.input(field).clone();
            let subscription =
                cx.subscribe_in(&input, window, move |this, _, event, window, cx| {
                    if fields::commits(event) {
                        this.commit_field(field, window, cx);
                    } else if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        // The template example follows the draft, so a keystroke
                        // repaints the hint under the field.
                        cx.notify();
                    }
                });
            self.input_events.push(subscription);
        }
        self.inputs = Some(inputs);
    }

    /// Commits one text field when the user presses Enter or leaves it.
    fn commit_field(&mut self, field: LoggingField, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let values = self.values(cx);
        let Some(input) = self
            .inputs
            .as_ref()
            .map(|inputs| inputs.input(field).clone())
        else {
            return;
        };
        let saved = field.saved(&values);
        let draft = input.read(cx).value().to_string();
        let index = field.index();
        match commit_for(field, &draft, &saved) {
            Commit::Refused(key) => {
                let message = self.refusal_message(cx, field, key);
                self.field_errors[index] = Some(message);
                cx.notify();
            }
            Commit::Unchanged(text) => {
                self.field_errors[index] = None;
                fields::write_text(&input, text, window, cx);
                cx.notify();
            }
            Commit::Save { text, edit } => {
                self.field_errors[index] = None;
                fields::write_text(&input, text, window, cx);
                self.save_edit(edit, cx);
            }
        }
    }
}

/// The text field a search target focuses, when it names one.
fn search_field(target: usize) -> Option<LoggingField> {
    match target {
        5 => Some(LoggingField::NameTemplate),
        6 => Some(LoggingField::MaxFileSize),
        8 => Some(LoggingField::RetentionDays),
        9 => Some(LoggingField::MaxTotalMb),
        _ => None,
    }
}

/// Test access to the page's fields, status and pending write.
#[cfg(test)]
impl LoggingSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn status(&self) -> Option<&TerminalLogStatus> {
        self.status.as_ref()
    }

    pub(crate) fn confirming_record_input(&self) -> bool {
        self.confirming_record_input
    }

    pub(crate) fn field_error(&self, field: LoggingField) -> Option<&str> {
        self.field_errors[field.index()].as_deref()
    }

    /// One text field's draft text, or `None` before the page rendered.
    pub(crate) fn field_text(&self, field: LoggingField, cx: &App) -> Option<String> {
        self.inputs
            .as_ref()
            .map(|inputs| inputs.input(field).read(cx).value().to_string())
    }

    /// Replaces the backend, so a test reads a status without services.
    pub(crate) fn set_backend(&mut self, backend: Arc<dyn LoggingBackend>) {
        self.backend = backend;
    }
}
