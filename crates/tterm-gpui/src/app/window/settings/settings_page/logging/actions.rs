//! Saving the Logging page's choices and reading the running log manager.
//!
//! Every control that is not a text field saves through
//! [`LoggingSetting::save_edit`], which goes through the shared
//! [`ConfigState`](crate::config_state::ConfigState) path so the file and the
//! manager agree before the snapshot is published. The text fields commit
//! through the page and end up here too.
//!
//! The status reads, the retry and the directory buttons reach outside the page
//! through [`LoggingBackend`](super::status::LoggingBackend), whose blocking
//! work runs on the shared runtime instead of the UI thread. Without services
//! the offline backend answers with no status, so a preview window renders the
//! saved choices with nothing to report.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{Context, Window};
use tterm_core::config::logging_file::LoggingSettingsEdit;
use tterm_core::events::session_log::{SessionLogEvent, TerminalLogStatus};
use tterm_core::i18n::keys;

use super::LoggingSetting;
use super::values::LogFormat;

impl LoggingSetting {
    /// Saves one Logging settings edit through the shared save path.
    ///
    /// A second edit is refused while a write is in flight; the visible
    /// controls are disabled for the same reason, so the refusal only guards
    /// against a programmatic double save.
    pub(super) fn save_edit(&mut self, edit: LoggingSettingsEdit, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let log = self.log.clone();
        let task = self
            .config
            .update(cx, |config, cx| config.save_logging_settings(log, edit, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await.map(|_| ());
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    /// Enables or disables logging for current and future sessions.
    pub(super) fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving || self.values(cx).enabled == enabled {
            return;
        }
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_enabled: Some(enabled),
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Turns input recording off at once; turning it on asks first.
    pub(super) fn set_record_input(&mut self, record: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if record {
            if self.values(cx).record_input {
                return;
            }
            self.confirming_record_input = true;
            self.error = None;
            cx.notify();
            return;
        }
        if !self.values(cx).record_input {
            self.confirming_record_input = false;
            cx.notify();
            return;
        }
        self.confirming_record_input = false;
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_record_input: Some(false),
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Saves input recording after the user agreed that it writes secrets.
    pub(super) fn confirm_record_input(&mut self, cx: &mut Context<Self>) {
        if !self.confirming_record_input || self.saving {
            return;
        }
        self.confirming_record_input = false;
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_record_input: Some(true),
                record_input_confirmed: true,
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Closes the confirmation without changing input recording.
    pub(super) fn cancel_record_input(&mut self, cx: &mut Context<Self>) {
        if !self.confirming_record_input {
            return;
        }
        self.confirming_record_input = false;
        cx.notify();
    }

    /// Stores the format a session writes.
    pub(super) fn set_format(&mut self, format: LogFormat, cx: &mut Context<Self>) {
        if self.saving || self.values(cx).format == format {
            return;
        }
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_format: Some(format.as_str().to_string()),
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Stores whether plain-text lines start with their time.
    ///
    /// A raw-only log has no plain-text lines, so the switch is inert then and
    /// the page greys it out instead of storing a setting nothing reads.
    pub(super) fn set_plain_timestamps(&mut self, timestamps: bool, cx: &mut Context<Self>) {
        let values = self.values(cx);
        if self.saving || values.format == LogFormat::Raw || values.plain_timestamps == timestamps {
            return;
        }
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_plain_timestamps: Some(timestamps),
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Stores whether finished log files are gzipped.
    pub(super) fn set_compress(&mut self, compress: bool, cx: &mut Context<Self>) {
        if self.saving || self.values(cx).compress == compress {
            return;
        }
        self.save_edit(
            LoggingSettingsEdit {
                terminal_log_compress: Some(compress),
                ..LoggingSettingsEdit::default()
            },
            cx,
        );
    }

    /// Reads the manager's status again.
    pub(super) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        self.status_reading = true;
        cx.spawn(async move |this, cx| {
            let result = backend.status().await;
            let _ = this.update(cx, |this, cx| this.apply_status(result, cx));
        })
        .detach();
    }

    /// Asks the manager to apply the saved settings again after a failure.
    pub(super) fn retry(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.status_reading {
            return;
        }
        let backend = Arc::clone(&self.backend);
        self.status_reading = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = backend.retry().await;
            let _ = this.update(cx, |this, cx| this.apply_status(result, cx));
        })
        .detach();
    }

    /// Shows the log directory in the system file manager.
    pub(super) fn open_directory(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let directory = self.directory(cx);
        if directory.trim().is_empty() {
            return;
        }
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |this, cx| {
            let result = backend.open_directory(PathBuf::from(directory)).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.status_error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks the window to open the saved-log library.
    pub(super) fn browse_logs(&mut self, cx: &mut Context<Self>) {
        cx.emit(super::LoggingSettingEvent::OpenLogLibrary);
    }

    /// Applies one session-log event while the page is showing.
    ///
    /// The window forwards every event it receives. A page that is not open
    /// keeps nothing, because the next visit reads the status again.
    pub(crate) fn apply_live_event(&mut self, event: &SessionLogEvent, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        match event {
            SessionLogEvent::Status(status) => {
                self.status = Some(status.clone());
                self.status_error = None;
                cx.notify();
            }
            SessionLogEvent::Error(error) => {
                self.status_error = Some(error.message.clone());
                cx.notify();
            }
        }
    }

    /// Asks where the files should go, then saves that directory.
    ///
    /// A cancelled prompt changes nothing, and a page that closed while the
    /// prompt was open drops the answer instead of writing behind the user.
    pub(super) fn choose_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let prompt = self.text(cx, keys::logging_settings::CHOOSE);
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
            let Some(path) = selected else {
                return;
            };
            let directory = path.to_string_lossy().into_owned();
            let _ = this.update(cx, |this, cx| {
                if !this.is_open() {
                    return;
                }
                this.save_edit(
                    LoggingSettingsEdit {
                        terminal_log_directory: Some(directory),
                        ..LoggingSettingsEdit::default()
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Publishes a status read, or the message that says why it failed.
    fn apply_status(
        &mut self,
        result: Result<Option<TerminalLogStatus>, String>,
        cx: &mut Context<Self>,
    ) {
        self.status_reading = false;
        match result {
            Ok(status) => {
                self.status = status;
                self.status_error = None;
            }
            Err(error) => self.status_error = Some(error),
        }
        cx.notify();
    }

    /// Waits for the shared save so the page can show its result and enable
    /// the controls again; [`ConfigState`](crate::config_state::ConfigState)
    /// publishes the accepted edit itself.
    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => {
                self.error = None;
                self.refresh_status(cx);
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }
}
