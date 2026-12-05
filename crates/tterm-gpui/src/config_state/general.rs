//! Saving the General settings page's choices and publishing a language
//! change to every open surface.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`LanguageChanged`] are
//! published after the file accepted the edit, because a failed write must not
//! change the language the window renders.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::core::blocking::run_blocking;
use tterm_core::i18n::language::Language;

#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;
use super::{ConfigState, pending_save_error};

const GENERAL_SETTINGS_SAVER_STOPPED: &str =
    "The General settings saver stopped before it reported a result.";

/// Writes one General settings edit through the shared core path.
///
/// The edit only sets the fields the page changed, so the core writer leaves
/// every other key of the config file as it is.
pub(crate) type GeneralSettingsWriter =
    Arc<dyn Fn(&GeneralSettingsEdit) -> Result<(), String> + Send + Sync>;

/// Emitted after the strict config file accepted a General settings change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageChanged {
    /// The language the window and the shared catalogue switch to.
    pub language: Language,
}

impl EventEmitter<LanguageChanged> for ConfigState {}

impl ConfigState {
    /// Saves the General settings page's choices as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so a refused value such as an unknown SFTP start directory writes
    /// nothing. An edit that changes none of the page's fields skips the write.
    /// The snapshot and [`LanguageChanged`] are published only after the strict
    /// config file write succeeds. A second edit is refused while any setting
    /// save is pending. Dropping the returned task still lets the write finish
    /// and releases the pending state.
    pub fn save_general_settings(
        &mut self,
        edit: GeneralSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !general_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(()));
        }
        let language = edit
            .language
            .filter(|_| preview.language != self.config.language);
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.general_settings_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(&written)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(general_settings_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved general settings: {error}"
                            );
                        }
                        // Running transfers must adopt a new cap at once, the
                        // way the Tauri client applies it after its save.
                        tterm_core::sftp::internal::api::apply_bandwidth_limits(&state.config);
                        if let Some(language) = language {
                            cx.emit(LanguageChanged { language });
                        }
                        cx.notify();
                    });
                    Ok(())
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
                .unwrap_or_else(|_| Err(general_settings_saver_stopped()))
        })
    }

    /// Saves the interface language, leaving every other General setting as the
    /// file already has it.
    ///
    /// The snapshot and [`LanguageChanged`] are published only after the strict
    /// config file write succeeds, so a failed write leaves the current
    /// language in place and can be retried.
    pub fn save_language(
        &mut self,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.save_general_settings(
            GeneralSettingsEdit {
                language: Some(language),
                ..GeneralSettingsEdit::default()
            },
            cx,
        )
    }

    /// Creates the state with a General settings writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_general_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: GeneralSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.general_settings_writer = writer;
        state
    }

    /// Replaces the General settings writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_general_settings_writer(&mut self, writer: GeneralSettingsWriter) {
        self.general_settings_writer = writer;
    }
}

/// Whether any field the General settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn general_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.language != after.language
        || before.startup_session_restore_mode != after.startup_session_restore_mode
        || before.restore_terminal_content != after.restore_terminal_content
        || before.resume_agent_sessions != after.resume_agent_sessions
        || before.sftp_start_directory != after.sftp_start_directory
        || before.sftp_paste_upload_enabled != after.sftp_paste_upload_enabled
        || before.sftp_external_upload != after.sftp_external_upload
        || before.sftp_transfer_parallelism != after.sftp_transfer_parallelism
        || before.sftp_upload_limit_kib != after.sftp_upload_limit_kib
        || before.sftp_download_limit_kib != after.sftp_download_limit_kib
}

fn general_settings_saver_stopped() -> String {
    GENERAL_SETTINGS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::general_file::GeneralSettingsEdit;
    use tterm_core::config::limits::MAX_BANDWIDTH_LIMIT_KIB;
    use tterm_core::i18n::language::Language;

    use super::{ConfigState, GeneralSettingsWriter, LanguageChanged};

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn config_with(language: &str) -> AppConfig {
        AppConfig {
            language: language.to_string(),
            ..AppConfig::default()
        }
    }

    fn language(cx: &TestAppContext, state: &Entity<ConfigState>) -> String {
        cx.read(|app| state.read(app).config().language.clone())
    }

    fn save_pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    fn recording_writer(writes: Arc<Mutex<Vec<GeneralSettingsEdit>>>) -> GeneralSettingsWriter {
        Arc::new(move |edit| {
            writes.lock().expect("general writes").push(edit.clone());
            Ok(())
        })
    }

    fn subscribe_language(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
    ) -> Arc<Mutex<Vec<Language>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&events);
        cx.update(|cx| {
            cx.subscribe(state, move |_, event: &LanguageChanged, _| {
                recorded
                    .lock()
                    .expect("language events")
                    .push(event.language);
            })
            .detach();
        });
        events
    }

    fn save_language(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        language: Language,
    ) -> gpui_kit::Task<Result<(), String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_language(language, cx)))
    }

    fn save_edit(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        edit: GeneralSettingsEdit,
    ) -> gpui_kit::Task<Result<(), String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_general_settings(edit, cx)))
    }

    /// Restores the shared SFTP bandwidth budgets when a test that saves a
    /// limit ends, so a later test in the same process never transfers
    /// throttled.
    struct UnlimitedOnDrop;

    impl Drop for UnlimitedOnDrop {
        fn drop(&mut self) {
            tterm_core::sftp::internal::api::apply_bandwidth_limits(&AppConfig::default());
        }
    }

    type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

    /// Releases a blocked writer when it drops, so a failed assertion cannot
    /// hang the Tokio runtime while it waits for blocking tasks to finish.
    struct ReleaseOnDrop(WriterLatch);

    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            let (lock, condvar) = &*self.0;
            *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
            condvar.notify_all();
        }
    }

    fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> GeneralSettingsWriter {
        Arc::new(move |_| {
            let _ = entered.send(());
            let (lock, condvar) = &*latch;
            let mut released = lock
                .lock()
                .map_err(|_| "the writer latch was poisoned".to_string())?;
            while !*released {
                released = condvar
                    .wait(released)
                    .map_err(|_| "the writer latch was poisoned".to_string())?;
            }
            Ok(())
        })
    }

    async fn wait_until(cx: &TestAppContext, mut condition: impl FnMut(&TestAppContext) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition(cx) {
            assert!(Instant::now() < deadline, "timed out waiting for the save");
            cx.executor().timer(Duration::from_millis(10)).await;
        }
    }

    #[gpui_kit::test]
    async fn saving_a_new_language_updates_the_snapshot_and_emits_it(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        let events = subscribe_language(cx, &state);
        cx.executor().allow_parking();

        let result = save_language(cx, &state, Language::Zh).await;

        assert_eq!(result, Ok(()));
        assert_eq!(language(cx, &state), "zh");
        assert_eq!(*events.lock().expect("language events"), [Language::Zh]);
        assert_eq!(
            writes.lock().expect("general writes")[0].language,
            Some(Language::Zh)
        );
        assert!(!save_pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn saving_the_saved_language_skips_the_write_and_the_event(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("zh"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        let events = subscribe_language(cx, &state);
        cx.executor().allow_parking();

        let result = save_language(cx, &state, Language::Zh).await;

        assert_eq!(result, Ok(()));
        assert!(writes.lock().expect("general writes").is_empty());
        assert!(events.lock().expect("language events").is_empty());
        assert_eq!(language(cx, &state), "zh");
    }

    #[gpui_kit::test]
    async fn saving_general_settings_updates_the_startup_and_sftp_fields(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        let events = subscribe_language(cx, &state);
        cx.executor().allow_parking();

        let edit = GeneralSettingsEdit {
            startup_session_restore_mode: Some("some-future-mode".to_string()),
            restore_terminal_content: Some(false),
            resume_agent_sessions: Some(false),
            sftp_start_directory: Some("terminal".to_string()),
            sftp_paste_upload_enabled: Some(true),
            sftp_external_upload: Some("auto".to_string()),
            ..GeneralSettingsEdit::default()
        };
        let result = cx
            .update(|cx| state.update(cx, |state, cx| state.save_general_settings(edit, cx)))
            .await;

        assert_eq!(result, Ok(()));
        assert_eq!(writes.lock().expect("general writes").len(), 1);
        let config = cx.read(|app| state.read(app).config().clone());
        // An unknown restore mode falls back to the stored default, so the
        // published snapshot carries what the next launch loads.
        assert_eq!(config.startup_session_restore_mode, "all");
        assert!(!config.restore_terminal_content);
        assert!(!config.resume_agent_sessions);
        assert_eq!(config.sftp_start_directory, "terminal");
        assert!(config.sftp_paste_upload_enabled);
        assert_eq!(config.sftp_external_upload, "auto");
        assert_eq!(config.language, "en");
        assert!(events.lock().expect("language events").is_empty());
    }

    #[gpui_kit::test]
    async fn saving_the_transfer_settings_updates_the_snapshot(cx: &mut TestAppContext) {
        let _unlimited = UnlimitedOnDrop;
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save_edit(
            cx,
            &state,
            GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(8),
                sftp_upload_limit_kib: Some(512),
                sftp_download_limit_kib: Some(2048),
                ..GeneralSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result, Ok(()));
        assert_eq!(writes.lock().expect("general writes").len(), 1);
        let config = cx.read(|app| state.read(app).config().clone());
        assert_eq!(config.sftp_transfer_parallelism, 8);
        assert_eq!(config.sftp_upload_limit_kib, 512);
        assert_eq!(config.sftp_download_limit_kib, 2048);

        // A later edit stores a new cap and keeps the other one.
        let result = save_edit(
            cx,
            &state,
            GeneralSettingsEdit {
                sftp_upload_limit_kib: Some(0),
                ..GeneralSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result, Ok(()));
        assert_eq!(
            cx.read(|app| state.read(app).config().sftp_upload_limit_kib),
            0
        );
        assert_eq!(
            cx.read(|app| state.read(app).config().sftp_download_limit_kib),
            2048
        );
    }

    #[gpui_kit::test]
    async fn the_transfer_settings_are_clamped_and_unchanged_values_skip_the_write(
        cx: &mut TestAppContext,
    ) {
        let _unlimited = UnlimitedOnDrop;
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save_edit(
            cx,
            &state,
            GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(32),
                sftp_upload_limit_kib: Some(MAX_BANDWIDTH_LIMIT_KIB + 1),
                sftp_download_limit_kib: Some(0),
                ..GeneralSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result, Ok(()));
        assert_eq!(writes.lock().expect("general writes").len(), 1);
        let config = cx.read(|app| state.read(app).config().clone());
        assert_eq!(config.sftp_transfer_parallelism, 16);
        assert_eq!(config.sftp_upload_limit_kib, MAX_BANDWIDTH_LIMIT_KIB);
        assert_eq!(config.sftp_download_limit_kib, 0);

        // The same values again, including the ones that were clamped, set no
        // stored field and so write nothing.
        let result = save_edit(
            cx,
            &state,
            GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(16),
                sftp_upload_limit_kib: Some(MAX_BANDWIDTH_LIMIT_KIB),
                ..GeneralSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result, Ok(()));
        assert_eq!(writes.lock().expect("general writes").len(), 1);
    }

    #[gpui_kit::test]
    async fn an_unknown_start_directory_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: GeneralSettingsWriter = Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let edit = GeneralSettingsEdit {
            language: Some(Language::Zh),
            sftp_start_directory: Some("cwd".to_string()),
            ..GeneralSettingsEdit::default()
        };
        let result = cx
            .update(|cx| state.update(cx, |state, cx| state.save_general_settings(edit, cx)))
            .await;

        let error = result.expect_err("an unknown start directory is refused");
        assert!(error.contains("cwd"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert_eq!(language(cx, &state), "en");
        assert!(!save_pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_write_leaves_the_snapshot_and_remains_usable(cx: &mut TestAppContext) {
        let runtime = runtime();
        let fail = Arc::new(AtomicUsize::new(1));
        let writer_fail = Arc::clone(&fail);
        let writer: GeneralSettingsWriter = Arc::new(move |_| {
            if writer_fail.fetch_sub(1, Ordering::SeqCst) > 0 {
                Err("disk is full".to_string())
            } else {
                Ok(())
            }
        });
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        let events = subscribe_language(cx, &state);
        cx.executor().allow_parking();

        let result = save_language(cx, &state, Language::Zh).await;

        assert_eq!(result, Err("disk is full".to_string()));
        assert_eq!(language(cx, &state), "en");
        assert!(events.lock().expect("language events").is_empty());
        assert!(!save_pending(cx, &state));

        let result = save_language(cx, &state, Language::Zh).await;

        assert_eq!(result, Ok(()));
        assert_eq!(language(cx, &state), "zh");
        assert_eq!(*events.lock().expect("language events"), [Language::Zh]);
    }

    #[gpui_kit::test]
    async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_writer(config_with("en"), runtime.handle(), Arc::new(|_| Ok(())))
            })
        });
        cx.update(|cx| {
            state.update(cx, |state, _| {
                state.set_general_settings_writer(recording_writer(Arc::clone(&writes)));
            });
        });
        cx.executor().allow_parking();

        let result = save_language(cx, &state, Language::Zh).await;

        assert_eq!(result, Ok(()));
        assert_eq!(writes.lock().expect("general writes").len(), 1);
        assert_eq!(language(cx, &state), "zh");
    }

    #[gpui_kit::test]
    async fn refuses_an_overlapping_save_without_changing_the_setting(cx: &mut TestAppContext) {
        let runtime = runtime();
        let (entered_tx, entered_rx) = mpsc::channel();
        let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
        let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
        let writer = blocking_writer(entered_tx, Arc::clone(&latch));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_general_settings_writer(
                    config_with("en"),
                    runtime.handle(),
                    writer,
                )
            })
        });
        let events = subscribe_language(cx, &state);
        cx.executor().allow_parking();

        let first = save_language(cx, &state, Language::Zh);
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the writer entered its blocking section");

        let second = save_language(cx, &state, Language::En).await;

        assert!(second.is_err(), "a second edit waits for the first save");
        assert_eq!(language(cx, &state), "en");
        assert!(events.lock().expect("language events").is_empty());

        {
            let (lock, condvar) = &*latch;
            *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
            condvar.notify_all();
        }
        assert_eq!(first.await, Ok(()));
        wait_until(cx, |cx| !save_pending(cx, &state)).await;
        assert_eq!(language(cx, &state), "zh");
        assert_eq!(*events.lock().expect("language events"), [Language::Zh]);

        drop(release_on_drop);
    }
}
