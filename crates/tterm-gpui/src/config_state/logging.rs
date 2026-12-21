//! Saving the Logging settings page's choices and applying them to the running
//! log manager.
//!
//! The strict config write and the manager update run on the shared core
//! blocking worker, so the UI thread only queues the edit. The snapshot is
//! published after the file accepted the edit and the manager accepted the
//! saved settings, because a value it would refuse — an unknown format, a
//! template pointing outside the log directory — must not reach the page as if
//! the next launch would load it.
//!
//! Recording input writes what the user types, including passwords typed at
//! prompts that do not echo, so the confirmation that turning it on requires
//! travels with the edit and is checked before anything is written.

use std::sync::Arc;

use gpui_kit::{Context, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::logging_file::LoggingSettingsEdit;
use tterm_core::core::blocking::run_blocking;
use tterm_core::session_log::LogContext;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const LOGGING_SETTINGS_SAVER_STOPPED: &str =
    "The Logging settings saver stopped before it reported a result.";

/// Writes one Logging settings edit through the shared core path.
///
/// With a running log manager the edit is saved and applied to it, so open and
/// future sessions follow the new choices without a restart. Without one — a
/// window that started without services — only the config file is written,
/// because there is no manager to apply anything to.
pub(crate) type LoggingSettingsWriter = Arc<
    dyn Fn(Option<&LogContext>, &LoggingSettingsEdit) -> Result<AppConfig, String> + Send + Sync,
>;

impl ConfigState {
    /// Saves the Logging settings page's choices as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unconfirmed input-recording request, an unknown format or a
    /// template the log manager cannot use writes nothing. An edit that
    /// changes none of the page's fields skips the write. The snapshot is
    /// published only after the strict config file accepted the edit and the
    /// log manager accepted the saved settings, so a refused value leaves the
    /// current choices in place and can be retried. A second edit is refused
    /// while any setting save is pending. Dropping the returned task still lets
    /// the write finish and releases the pending state.
    pub fn save_logging_settings(
        &mut self,
        log: Option<LogContext>,
        edit: LoggingSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<AppConfig, String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !logging_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(preview));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.logging_settings_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(log.as_ref(), &written)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(logging_settings_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved logging settings: {error}"
                            );
                        }
                        cx.notify();
                    });
                    Ok(saved)
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(logging_settings_saver_stopped()))
        })
    }

    /// Creates the state with a Logging settings writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_logging_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: LoggingSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.logging_settings_writer = writer;
        state
    }

    /// Replaces the Logging settings writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_logging_settings_writer(&mut self, writer: LoggingSettingsWriter) {
        self.logging_settings_writer = writer;
    }
}

/// Whether any field the Logging settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn logging_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.terminal_log_enabled != after.terminal_log_enabled
        || before.terminal_log_directory != after.terminal_log_directory
        || before.terminal_log_format != after.terminal_log_format
        || before.terminal_log_name_template != after.terminal_log_name_template
        || before.terminal_log_max_file_size_mb != after.terminal_log_max_file_size_mb
        || before.terminal_log_compress != after.terminal_log_compress
        || before.terminal_log_plain_timestamps != after.terminal_log_plain_timestamps
        || before.terminal_log_record_input != after.terminal_log_record_input
        || before.terminal_log_retention_days != after.terminal_log_retention_days
        || before.terminal_log_max_total_mb != after.terminal_log_max_total_mb
}

fn logging_settings_saver_stopped() -> String {
    LOGGING_SETTINGS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::limits::TERMINAL_LOG_MAX_TOTAL_MB;
    use tterm_core::config::logging_file::LoggingSettingsEdit;
    use tterm_core::events::recording::RecordingEventSink;
    use tterm_core::session_log::{LogContext, SessionLogState};

    use super::{ConfigState, LoggingSettingsWriter};

    fn log_context() -> LogContext {
        LogContext {
            state: Arc::new(SessionLogState::default()),
            events: Arc::new(RecordingEventSink::default()),
        }
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn state(
        cx: &mut TestAppContext,
        config: AppConfig,
        writer: LoggingSettingsWriter,
    ) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let state =
            cx.new(|_| ConfigState::with_logging_settings_writer(config, runtime.handle(), writer));
        (runtime, state)
    }

    fn recording_writer(writes: Arc<Mutex<Vec<LoggingSettingsEdit>>>) -> LoggingSettingsWriter {
        Arc::new(move |_log, edit| {
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)?;
            writes.lock().expect("logging writes").push(edit.clone());
            Ok(saved)
        })
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        edit: LoggingSettingsEdit,
    ) -> gpui_kit::Task<Result<AppConfig, String>> {
        let log = log_context();
        cx.update(|cx| {
            state.update(cx, |state, cx| {
                state.save_logging_settings(Some(log), edit, cx)
            })
        })
    }

    fn saved(cx: &TestAppContext, state: &Entity<ConfigState>) -> AppConfig {
        cx.read(|app| state.read(app).config().clone())
    }

    fn every_field() -> LoggingSettingsEdit {
        LoggingSettingsEdit {
            terminal_log_enabled: Some(false),
            terminal_log_directory: Some("  D:\\logs  ".to_string()),
            terminal_log_format: Some("plain".to_string()),
            terminal_log_name_template: Some("  {profile}/{date}  ".to_string()),
            terminal_log_max_file_size_mb: Some(256),
            terminal_log_compress: Some(true),
            terminal_log_plain_timestamps: Some(false),
            terminal_log_record_input: Some(false),
            record_input_confirmed: false,
            terminal_log_retention_days: Some(30),
            terminal_log_max_total_mb: Some(4_096),
        }
    }

    #[gpui_kit::test]
    async fn an_accepted_save_publishes_the_normalized_snapshot(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );

        let result = save(cx, &state, every_field()).await;

        assert!(result.is_ok(), "the save succeeds: {result:?}");
        assert_eq!(writes.lock().expect("logging writes").len(), 1);
        let config = saved(cx, &state);
        assert!(!config.terminal_log_enabled);
        // The writer trims the directory the page typed with spaces.
        assert_eq!(config.terminal_log_directory, "D:\\logs");
        assert_eq!(config.terminal_log_format, "plain");
        assert_eq!(config.terminal_log_name_template, "{profile}/{date}");
        assert_eq!(config.terminal_log_max_file_size_mb, 256);
        assert!(config.terminal_log_compress);
        assert!(!config.terminal_log_plain_timestamps);
        assert!(!config.terminal_log_record_input);
        assert_eq!(config.terminal_log_retention_days, 30);
        assert_eq!(config.terminal_log_max_total_mb, 4_096);
        assert!(!cx.read(|app| state.read(app).is_save_pending()));
    }

    #[gpui_kit::test]
    async fn the_saved_limits_are_the_clamped_ones(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_max_total_mb: Some(TERMINAL_LOG_MAX_TOTAL_MB + 1),
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok(), "the clamped edit is accepted: {result:?}");
        assert_eq!(
            saved(cx, &state).terminal_log_max_total_mb,
            TERMINAL_LOG_MAX_TOTAL_MB
        );
    }

    #[gpui_kit::test]
    async fn an_unconfirmed_input_recording_request_never_reaches_the_writer(
        cx: &mut TestAppContext,
    ) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_record_input: Some(true),
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        let error = result.expect_err("an unconfirmed request is refused");
        assert!(error.contains("confirmed"), "{error}");
        assert!(writes.lock().expect("logging writes").is_empty());
        assert!(!saved(cx, &state).terminal_log_record_input);
    }

    #[gpui_kit::test]
    async fn a_confirmed_input_recording_request_is_saved(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_record_input: Some(true),
                record_input_confirmed: true,
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok(), "the confirmed edit is saved: {result:?}");
        assert!(saved(cx, &state).terminal_log_record_input);
    }

    #[gpui_kit::test]
    async fn an_unknown_format_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: LoggingSettingsWriter = Arc::new(move |_log, _edit| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(AppConfig::default())
        });
        let (_runtime, state) = state(cx, AppConfig::default(), writer);

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_format: Some("asciinema".to_string()),
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        let error = result.expect_err("an unknown format is refused");
        assert!(error.contains("asciinema"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert_eq!(
            saved(cx, &state).terminal_log_format,
            AppConfig::default().terminal_log_format
        );
    }

    #[gpui_kit::test]
    async fn a_failed_write_keeps_the_snapshot(cx: &mut TestAppContext) {
        let writer: LoggingSettingsWriter = Arc::new(|_log, _edit| Err("disk is full".to_string()));
        let (_runtime, state) = state(cx, AppConfig::default(), writer);

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_enabled: Some(true),
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result.err(), Some("disk is full".to_string()));
        assert_eq!(
            saved(cx, &state).terminal_log_enabled,
            AppConfig::default().terminal_log_enabled
        );
        assert!(!cx.read(|app| state.read(app).is_save_pending()));
    }

    #[gpui_kit::test]
    async fn an_unchanged_edit_skips_the_write(cx: &mut TestAppContext) {
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: LoggingSettingsWriter = Arc::new(move |_log, _edit| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(AppConfig::default())
        });
        let (_runtime, state) = state(cx, AppConfig::default(), writer);

        let result = save(
            cx,
            &state,
            LoggingSettingsEdit {
                terminal_log_enabled: Some(AppConfig::default().terminal_log_enabled),
                terminal_log_compress: Some(AppConfig::default().terminal_log_compress),
                ..LoggingSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(writes.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    async fn a_save_without_a_log_manager_still_writes_the_config(cx: &mut TestAppContext) {
        let seen = Arc::new(Mutex::new(None));
        let recorded = Arc::clone(&seen);
        let writer: LoggingSettingsWriter = Arc::new(move |log, edit| {
            *recorded.lock().expect("the writer record") = Some(log.is_some());
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)?;
            Ok(saved)
        });
        let (_runtime, state) = state(cx, AppConfig::default(), writer);

        let result = cx
            .update(|cx| {
                state.update(cx, |state, cx| {
                    state.save_logging_settings(
                        None,
                        LoggingSettingsEdit {
                            terminal_log_compress: Some(true),
                            ..LoggingSettingsEdit::default()
                        },
                        cx,
                    )
                })
            })
            .await;

        assert!(result.is_ok(), "{result:?}");
        assert_eq!(*seen.lock().expect("the writer record"), Some(false));
        assert!(saved(cx, &state).terminal_log_compress);
    }
}
