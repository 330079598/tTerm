//! Headless tests for the General settings write: each field the page edits
//! persists through the injected writer, publishes its snapshot, and skips the
//! write when nothing changed.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::config::limits::MAX_BANDWIDTH_LIMIT_KIB;
use tterm_core::i18n::language::Language;
use tterm_core::sftp::view::transfer::TransferDirectionPreference;

use super::{
    ConfigState, GeneralSettingsWriter, LanguageChanged, save_transfer_direction_preference,
};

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

fn config_with_direction(language: &str, direction: &str) -> AppConfig {
    AppConfig {
        language: language.to_string(),
        sftp_transfer_direction_preference: direction.to_string(),
        ..AppConfig::default()
    }
}

/// Records every edit and blocks the first call until the latch opens, so a
/// test can queue a newer choice while a save is still pending.
fn block_once_writer(
    writes: Arc<Mutex<Vec<GeneralSettingsEdit>>>,
    entered: mpsc::Sender<()>,
    latch: WriterLatch,
) -> GeneralSettingsWriter {
    let remaining = Arc::new(AtomicUsize::new(1));
    Arc::new(move |edit| {
        writes.lock().expect("general writes").push(edit.clone());
        if remaining.swap(0, Ordering::SeqCst) > 0 {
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
        }
        Ok(())
    })
}

fn spawn_direction_saver(
    cx: &mut TestAppContext,
    state: &Entity<ConfigState>,
    receiver: tokio::sync::watch::Receiver<TransferDirectionPreference>,
) -> gpui_kit::Task<Result<(), String>> {
    let config = state.clone();
    cx.update(|cx| {
        state.update(cx, |_, cx| {
            cx.spawn(async move |_, cx| {
                let mut receiver = receiver;
                save_transfer_direction_preference(&config, &mut receiver, cx).await
            })
        })
    })
}

fn saved_direction(cx: &TestAppContext, state: &Entity<ConfigState>) -> String {
    cx.read(|app| {
        state
            .read(app)
            .config()
            .sftp_transfer_direction_preference
            .clone()
    })
}

fn saved_direction_edits(writes: &Arc<Mutex<Vec<GeneralSettingsEdit>>>) -> Vec<String> {
    writes
        .lock()
        .expect("general writes")
        .iter()
        .filter_map(|edit| edit.sftp_transfer_direction_preference.clone())
        .collect()
}

#[gpui_kit::test]
async fn a_direction_choice_waits_for_pending_and_keeps_the_latest(cx: &mut TestAppContext) {
    let _restore = UnlimitedOnDrop;
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = block_once_writer(Arc::clone(&writes), entered_tx, Arc::clone(&latch));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(
                config_with_direction("en", "balanced"),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let language_save = save_language(cx, &state, Language::Zh);
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the language write entered its blocking section");

    let (preference_tx, preference_rx) =
        tokio::sync::watch::channel(TransferDirectionPreference::Balanced);
    let first = TransferDirectionPreference::UploadFirst;
    let latest = TransferDirectionPreference::DownloadFirst;
    let latest_saved = latest.as_config_str().to_owned();
    preference_tx.send_replace(first);
    let worker = spawn_direction_saver(cx, &state, preference_rx);

    // The worker sees the pending language save before the newer choice.
    cx.executor().timer(Duration::from_millis(60)).await;
    preference_tx.send_replace(latest);

    {
        let (lock, condvar) = &*latch;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }
    assert_eq!(language_save.await, Ok(()));
    assert_eq!(worker.await, Ok(()));

    assert_eq!(saved_direction_edits(&writes), ["download_first"]);
    assert_eq!(saved_direction(cx, &state), latest_saved);
    drop(release_on_drop);
}

#[gpui_kit::test]
async fn a_direction_choice_arriving_during_its_write_is_saved_after_it(cx: &mut TestAppContext) {
    let _restore = UnlimitedOnDrop;
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = block_once_writer(Arc::clone(&writes), entered_tx, Arc::clone(&latch));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(
                config_with_direction("en", "balanced"),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let (preference_tx, preference_rx) =
        tokio::sync::watch::channel(TransferDirectionPreference::Balanced);
    let first = TransferDirectionPreference::UploadFirst;
    let latest = TransferDirectionPreference::DownloadFirst;
    let first_saved = first.as_config_str().to_owned();
    let latest_saved = latest.as_config_str().to_owned();
    preference_tx.send_replace(first);
    let worker = spawn_direction_saver(cx, &state, preference_rx);

    wait_until(cx, |_| entered_rx.try_recv().is_ok()).await;
    preference_tx.send_replace(latest);

    {
        let (lock, condvar) = &*latch;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }
    assert_eq!(worker.await, Ok(()));

    assert_eq!(
        saved_direction_edits(&writes),
        [first_saved, latest_saved.clone()]
    );
    assert_eq!(saved_direction(cx, &state), latest_saved);
    drop(release_on_drop);
}

#[gpui_kit::test]
async fn a_failed_direction_save_returns_the_error_and_keeps_the_stored_choice(
    cx: &mut TestAppContext,
) {
    let _restore = UnlimitedOnDrop;
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&writes);
    let writer: GeneralSettingsWriter = Arc::new(move |edit| {
        recorded.lock().expect("general writes").push(edit.clone());
        Err("disk is full".to_string())
    });
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(
                config_with_direction("en", "balanced"),
                runtime.handle(),
                writer,
            )
        })
    });
    cx.executor().allow_parking();

    let (preference_tx, preference_rx) =
        tokio::sync::watch::channel(TransferDirectionPreference::Balanced);
    let wanted = TransferDirectionPreference::DownloadFirst;
    let wanted_saved = wanted.as_config_str().to_owned();
    preference_tx.send_replace(wanted);
    let worker = spawn_direction_saver(cx, &state, preference_rx);

    assert_eq!(worker.await, Err("disk is full".to_string()));
    assert_eq!(saved_direction_edits(&writes), [wanted_saved]);
    assert_eq!(saved_direction(cx, &state), "balanced");
}

#[gpui_kit::test]
async fn saving_a_new_language_updates_the_snapshot_and_emits_it(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("zh"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
async fn the_delete_command_threshold_is_clamped_and_unchanged_values_skip_the_write(
    cx: &mut TestAppContext,
) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let result = save_edit(
        cx,
        &state,
        GeneralSettingsEdit {
            sftp_delete_command_threshold: Some(500),
            ..GeneralSettingsEdit::default()
        },
    )
    .await;

    assert_eq!(result, Ok(()));
    assert_eq!(
        cx.read(|app| state.read(app).config().sftp_delete_command_threshold),
        500
    );

    // A threshold outside the accepted range stores the nearest bound.
    for (asked, expected) in [(0, 1), (20_000, 10_000)] {
        let result = save_edit(
            cx,
            &state,
            GeneralSettingsEdit {
                sftp_delete_command_threshold: Some(asked),
                ..GeneralSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result, Ok(()), "a threshold of {asked} is accepted");
        assert_eq!(
            cx.read(|app| state.read(app).config().sftp_delete_command_threshold),
            expected
        );
    }
    assert_eq!(writes.lock().expect("general writes").len(), 3);

    // A threshold that normalizes to the stored one starts no write.
    let result = save_edit(
        cx,
        &state,
        GeneralSettingsEdit {
            sftp_delete_command_threshold: Some(10_000),
            ..GeneralSettingsEdit::default()
        },
    )
    .await;

    assert_eq!(result, Ok(()));
    assert_eq!(writes.lock().expect("general writes").len(), 3);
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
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

#[gpui_kit::test]
async fn saving_the_editor_zmodem_and_throttling_fields_persists_each_one(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let edits = [
        GeneralSettingsEdit {
            sftp_external_editor: Some("code --wait".to_string()),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            zmodem_auto_detect_enabled: Some(false),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            zmodem_download_directory: Some("/tmp/zmodem".to_string()),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            background_throttling: Some("suspend".to_string()),
            ..GeneralSettingsEdit::default()
        },
    ];
    for (index, edit) in edits.into_iter().enumerate() {
        let result = save_edit(cx, &state, edit).await;

        assert_eq!(result, Ok(()), "edit {index} is accepted");
        assert_eq!(
            writes.lock().expect("general writes").len(),
            index + 1,
            "each changed field writes once"
        );
        assert!(!save_pending(cx, &state));
    }

    let config = cx.read(|app| state.read(app).config().clone());
    // The stored editor is trimmed and the unknown-free choices are kept
    // exactly as the page saved them.
    assert_eq!(config.sftp_external_editor, "code --wait");
    assert!(!config.zmodem_auto_detect_enabled);
    assert_eq!(config.zmodem_download_directory, "/tmp/zmodem");
    assert_eq!(config.background_throttling, "suspend");
    assert_eq!(config.language, "en");
}

#[gpui_kit::test]
async fn the_editor_zmodem_and_throttling_fields_skip_an_unchanged_write(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = cx.update(|cx| {
        cx.new(|_| {
            ConfigState::with_general_settings_writer(config_with("en"), runtime.handle(), writer)
        })
    });
    cx.executor().allow_parking();

    let saved = GeneralSettingsEdit {
        sftp_external_editor: Some("  code  ".to_string()),
        zmodem_auto_detect_enabled: Some(false),
        zmodem_download_directory: Some("  /tmp/zmodem  ".to_string()),
        // An unknown mode stores the default, which throttles.
        background_throttling: Some("some-future-mode".to_string()),
        ..GeneralSettingsEdit::default()
    };
    assert_eq!(save_edit(cx, &state, saved).await, Ok(()));
    assert_eq!(writes.lock().expect("general writes").len(), 1);

    // The same values again normalize to what the snapshot already holds, and
    // an unknown throttling mode falls back to the mode already stored, so
    // neither edit reaches the writer.
    let unchanged = [
        GeneralSettingsEdit {
            sftp_external_editor: Some(" code ".to_string()),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            zmodem_auto_detect_enabled: Some(false),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            zmodem_download_directory: Some("/tmp/zmodem".to_string()),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            background_throttling: Some("throttle".to_string()),
            ..GeneralSettingsEdit::default()
        },
        GeneralSettingsEdit {
            background_throttling: Some("still-unknown".to_string()),
            ..GeneralSettingsEdit::default()
        },
    ];
    for edit in unchanged {
        assert_eq!(save_edit(cx, &state, edit).await, Ok(()));
    }

    assert_eq!(writes.lock().expect("general writes").len(), 1);
    let config = cx.read(|app| state.read(app).config().clone());
    assert_eq!(config.sftp_external_editor, "code");
    assert!(!config.zmodem_auto_detect_enabled);
    assert_eq!(config.zmodem_download_directory, "/tmp/zmodem");
    assert_eq!(config.background_throttling, "throttle");
}
