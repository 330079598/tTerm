//! Headless tests for the Updates settings write: each field the page edits
//! persists through the injected writer, publishes its snapshot, and skips the
//! write when nothing changed.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{Entity, TestAppContext};
use tterm_core::config::AppConfig;
use tterm_core::config::updates_file::UpdateSettingsEdit;

use super::{ConfigState, UpdateSettingsWriter, UpdatesChanged, isolated_update_settings_writer};

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn test_config() -> AppConfig {
    AppConfig {
        update_channel: "stable".to_string(),
        auto_download_updates: true,
        update_check_frequency: "daily".to_string(),
        ..AppConfig::default()
    }
}

fn channel(cx: &TestAppContext, state: &Entity<ConfigState>) -> String {
    cx.read(|app| state.read(app).config().update_channel.clone())
}

fn auto_download(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
    cx.read(|app| state.read(app).config().auto_download_updates)
}

fn frequency(cx: &TestAppContext, state: &Entity<ConfigState>) -> String {
    cx.read(|app| state.read(app).config().update_check_frequency.clone())
}

fn save_pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
    cx.read(|app| state.read(app).is_save_pending())
}

fn recording_writer(writes: Arc<Mutex<Vec<UpdateSettingsEdit>>>) -> UpdateSettingsWriter {
    Arc::new(move |edit| {
        writes.lock().expect("update writes").push(edit.clone());
        let mut saved = test_config();
        edit.apply_to_config(&mut saved)?;
        Ok(saved)
    })
}

fn subscribe_updates(
    cx: &mut TestAppContext,
    state: &Entity<ConfigState>,
) -> Arc<Mutex<Vec<UpdatesChanged>>> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&events);
    cx.update(|cx| {
        cx.subscribe(state, move |_, event: &UpdatesChanged, _| {
            recorded.lock().expect("update events").push(event.clone());
        })
        .detach();
    });
    events
}

fn state_with_writer(
    cx: &mut TestAppContext,
    runtime: &tokio::runtime::Runtime,
    writer: UpdateSettingsWriter,
) -> Entity<ConfigState> {
    cx.new(|_| ConfigState::with_update_settings_writer(test_config(), runtime.handle(), writer))
}

type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

/// Releases a blocked writer when it drops, so a failed assertion cannot hang
/// the Tokio runtime while it waits for blocking tasks to finish.
struct ReleaseOnDrop(WriterLatch);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.0;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }
}

fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> UpdateSettingsWriter {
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
        Ok(test_config())
    })
}

#[gpui_kit::test]
async fn saving_the_channel_updates_the_snapshot_and_emits_it(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("beta-dev".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(channel(cx, &state), "beta-dev");
    let emitted = events.lock().expect("update events");
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].update_channel, "beta-dev");
    assert!(emitted[0].auto_download_updates);
    assert_eq!(emitted[0].update_check_frequency, "daily");
    assert_eq!(
        writes.lock().expect("update writes")[0].update_channel,
        Some("beta-dev".to_string())
    );
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn saving_the_auto_download_switch_updates_the_snapshot_and_emits_it(
    cx: &mut TestAppContext,
) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| state.update(cx, |state, cx| state.save_auto_download_updates(false, cx)))
        .await;

    assert_eq!(result, Ok(()));
    assert!(!auto_download(cx, &state));
    let emitted = events.lock().expect("update events");
    assert_eq!(emitted.len(), 1);
    assert!(!emitted[0].auto_download_updates);
    assert_eq!(
        writes.lock().expect("update writes")[0].auto_download_updates,
        Some(false)
    );
}

#[gpui_kit::test]
async fn saving_the_check_frequency_updates_the_snapshot_and_emits_it(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_check_frequency("every-3-days".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(frequency(cx, &state), "every-3-days");
    let emitted = events.lock().expect("update events");
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].update_check_frequency, "every-3-days");
    assert_eq!(
        writes.lock().expect("update writes")[0].update_check_frequency,
        Some("every-3-days".to_string())
    );
}

#[gpui_kit::test]
async fn an_unknown_channel_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let writer: UpdateSettingsWriter = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(test_config())
    });
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("nightly".into(), cx)
            })
        })
        .await;

    let error = result.expect_err("an unknown channel is refused");
    assert!(error.contains("nightly"), "{error}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(channel(cx, &state), "stable");
    assert!(events.lock().expect("update events").is_empty());
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_unknown_frequency_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&writes);
    let writer: UpdateSettingsWriter = Arc::new(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(test_config())
    });
    let state = state_with_writer(cx, &runtime, writer);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_check_frequency("hourly".into(), cx)
            })
        })
        .await;

    let error = result.expect_err("an unknown frequency is refused");
    assert!(error.contains("hourly"), "{error}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert_eq!(frequency(cx, &state), "daily");
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn an_edit_that_changes_nothing_skips_the_write(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("stable".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Ok(()));
    assert!(writes.lock().expect("update writes").is_empty());
    assert!(events.lock().expect("update events").is_empty());
    assert_eq!(channel(cx, &state), "stable");
    assert!(!save_pending(cx, &state));
}

#[gpui_kit::test]
async fn a_failed_write_leaves_the_snapshot_and_remains_usable(cx: &mut TestAppContext) {
    let runtime = runtime();
    let fail = Arc::new(AtomicUsize::new(1));
    let writer_fail = Arc::clone(&fail);
    let writer: UpdateSettingsWriter = Arc::new(move |_| {
        if writer_fail.fetch_sub(1, Ordering::SeqCst) > 0 {
            Err("disk is full".to_string())
        } else {
            Ok(test_config())
        }
    });
    let state = state_with_writer(cx, &runtime, writer);
    let events = subscribe_updates(cx, &state);
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("beta-dev".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Err("disk is full".to_string()));
    assert_eq!(channel(cx, &state), "stable");
    assert!(events.lock().expect("update events").is_empty());
    assert!(!save_pending(cx, &state));

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("beta-dev".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(channel(cx, &state), "beta-dev");
    assert_eq!(events.lock().expect("update events").len(), 1);
}

#[gpui_kit::test]
async fn refuses_an_overlapping_save_without_changing_the_setting(cx: &mut TestAppContext) {
    let runtime = runtime();
    let (entered_tx, entered_rx) = mpsc::channel();
    let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
    let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
    let writer = blocking_writer(entered_tx, Arc::clone(&latch));
    let state = state_with_writer(cx, &runtime, writer);
    cx.executor().allow_parking();

    let first = cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.save_update_channel("beta-dev".into(), cx)
        })
    });
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the first write reaches the writer");

    let second = cx
        .update(|cx| state.update(cx, |state, cx| state.save_auto_download_updates(false, cx)))
        .await;

    let error = second.expect_err("a second edit is refused while one is pending");
    assert!(error.contains("already in progress"), "{error}");
    assert!(auto_download(cx, &state));

    let (lock, condvar) = &*latch;
    *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
    condvar.notify_all();
    let result = first.await;
    assert_eq!(result, Ok(()));
    assert_eq!(channel(cx, &state), "beta-dev");
    assert!(!save_pending(cx, &state));
    drop(release_on_drop);
}

#[gpui_kit::test]
async fn a_dropped_save_task_releases_the_pending_state(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let writer = recording_writer(Arc::clone(&writes));
    let state = state_with_writer(cx, &runtime, writer);
    cx.executor().allow_parking();

    drop(cx.update(|cx| {
        state.update(cx, |state, cx| {
            state.save_update_channel("beta-dev".into(), cx)
        })
    }));

    let deadline = Instant::now() + Duration::from_secs(5);
    while save_pending(cx, &state) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the dropped save to finish"
        );
        cx.executor().timer(Duration::from_millis(10)).await;
    }

    assert_eq!(channel(cx, &state), "beta-dev");
    assert_eq!(writes.lock().expect("update writes").len(), 1);
}

#[gpui_kit::test]
async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
    let runtime = runtime();
    let writes = Arc::new(Mutex::new(Vec::new()));
    let state =
        cx.new(|_| ConfigState::with_writer(test_config(), runtime.handle(), Arc::new(|_| Ok(()))));
    cx.update(|cx| {
        state.update(cx, |state, _| {
            state.set_update_settings_writer(recording_writer(Arc::clone(&writes)));
        });
    });
    cx.executor().allow_parking();

    let result = cx
        .update(|cx| {
            state.update(cx, |state, cx| {
                state.save_update_channel("beta-dev".into(), cx)
            })
        })
        .await;

    assert_eq!(result, Ok(()));
    assert_eq!(writes.lock().expect("update writes").len(), 1);
    assert_eq!(channel(cx, &state), "beta-dev");
}

#[test]
fn the_isolated_writer_reports_the_requested_fields() {
    let writer = isolated_update_settings_writer();

    let saved = writer(&UpdateSettingsEdit {
        update_channel: Some("beta-dev".to_string()),
        auto_download_updates: Some(false),
        update_check_frequency: Some("weekly".to_string()),
    })
    .expect("the isolated writer accepts an offered edit");

    assert_eq!(saved.update_channel, "beta-dev");
    assert!(!saved.auto_download_updates);
    assert_eq!(saved.update_check_frequency, "weekly");
    assert!(
        writer(&UpdateSettingsEdit {
            update_channel: Some("nightly".to_string()),
            ..UpdateSettingsEdit::default()
        })
        .is_err()
    );
}
