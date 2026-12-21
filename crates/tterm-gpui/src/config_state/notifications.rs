//! Saving the Notifications settings page's choices and publishing them to
//! every surface that reads a notification preference.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`NotificationSettingsChanged`]
//! are published after the file accepted the edit, because a failed write must
//! not leave the tab marks, the toasts or the bell announcing a choice the next
//! launch will not load.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const NOTIFICATION_SETTINGS_SAVER_STOPPED: &str =
    "The Notifications settings saver stopped before it reported a result.";

/// Writes one Notifications settings edit through the shared core path.
///
/// The production writer is
/// [`tterm_core::config::notification_file::save_notification_settings`], which
/// applies [`tterm_core::config::notification_file::update_notification_settings`]
/// to the standard config file. The edit only sets the fields the page changed,
/// so the core writer leaves every other key of the file as it is.
pub(crate) type NotificationSettingsWriter =
    Arc<dyn Fn(&NotificationSettingsEdit) -> Result<AppConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted a Notifications settings
/// change.
///
/// The tab marks, the toast stack, the bell and the agent announcements listen
/// for it to adopt the new choices, which a plain snapshot notification cannot
/// distinguish from a save that only moved another setting. Listeners read the
/// values from [`ConfigState::config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationSettingsChanged;

impl EventEmitter<NotificationSettingsChanged> for ConfigState {}

impl ConfigState {
    /// Saves the Notifications settings page's choices as one configuration
    /// edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unknown sound or bell style writes nothing. An edit that
    /// changes none of the page's fields skips the write. The snapshot and
    /// [`NotificationSettingsChanged`] are published only after the strict
    /// config file write succeeds, so a failed write leaves the current choices
    /// in place and can be retried. A second edit is refused while any setting
    /// save is pending. Dropping the returned task still lets the write finish
    /// and releases the pending state.
    pub fn save_notification_settings(
        &mut self,
        edit: NotificationSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<AppConfig, String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !notification_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(preview));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.notification_settings_writer);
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
                .unwrap_or_else(|_| Err(notification_settings_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved notification settings: {error}"
                            );
                        }
                        cx.emit(NotificationSettingsChanged);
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
                .unwrap_or_else(|_| Err(notification_settings_saver_stopped()))
        })
    }

    /// Creates the state with a Notifications settings writer controlled by a
    /// test.
    #[cfg(test)]
    pub(crate) fn with_notification_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: NotificationSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.notification_settings_writer = writer;
        state
    }

    /// Replaces the Notifications settings writer of a state built through
    /// another harness, so a test can observe the write without touching the
    /// config.
    #[cfg(test)]
    pub(crate) fn set_notification_settings_writer(&mut self, writer: NotificationSettingsWriter) {
        self.notification_settings_writer = writer;
    }
}

/// Whether any field the Notifications settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn notification_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.notifications_enabled != after.notifications_enabled
        || before.notify_sound != after.notify_sound
        || before.notify_sound_name != after.notify_sound_name
        || before.notify_sound_file != after.notify_sound_file
        || before.toast_max_visible != after.toast_max_visible
        || before.notify_command_finished != after.notify_command_finished
        || before.notify_command_min_secs != after.notify_command_min_secs
        || before.notify_terminal_requests != after.notify_terminal_requests
        || before.notify_agent_waiting != after.notify_agent_waiting
        || before.notify_agent_done != after.notify_agent_done
        || before.agent_config_dirs != after.agent_config_dirs
        || before.bell_style != after.bell_style
        || before.bell_notify != after.bell_notify
}

fn notification_settings_saver_stopped() -> String {
    NOTIFICATION_SETTINGS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::limits::{NOTIFY_COMMAND_MIN_SECS_RANGE, TOAST_MAX_VISIBLE_RANGE};
    use tterm_core::config::notification_file::NotificationSettingsEdit;

    use super::{ConfigState, NotificationSettingsChanged, NotificationSettingsWriter};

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
        writer: NotificationSettingsWriter,
    ) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let state = cx.new(|_| {
            ConfigState::with_notification_settings_writer(config, runtime.handle(), writer)
        });
        (runtime, state)
    }

    fn recording_writer(
        writes: Arc<Mutex<Vec<NotificationSettingsEdit>>>,
    ) -> NotificationSettingsWriter {
        Arc::new(move |edit| {
            writes
                .lock()
                .expect("notification writes")
                .push(edit.clone());
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)
                .expect("the recorded edit applies");
            Ok(saved)
        })
    }

    fn subscribe(cx: &mut TestAppContext, state: &Entity<ConfigState>) -> Arc<AtomicUsize> {
        let events = Arc::new(AtomicUsize::new(0));
        let recorded = Arc::clone(&events);
        cx.update(|cx| {
            cx.subscribe(state, move |_, _: &NotificationSettingsChanged, _| {
                recorded.fetch_add(1, Ordering::SeqCst);
            })
            .detach();
        });
        events
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        edit: NotificationSettingsEdit,
    ) -> gpui_kit::Task<Result<AppConfig, String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_notification_settings(edit, cx)))
    }

    fn pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    fn saved(cx: &TestAppContext, state: &Entity<ConfigState>) -> AppConfig {
        cx.read(|app| state.read(app).config().clone())
    }

    fn dirs(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(agent, dir)| ((*agent).to_owned(), (*dir).to_owned()))
            .collect()
    }

    type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

    fn release(latch: &WriterLatch) {
        let (lock, condvar) = &**latch;
        *lock.lock().expect("the writer latch") = true;
        condvar.notify_all();
    }

    /// Releases a blocked writer when it drops, so a failed assertion cannot
    /// hang the runtime while it waits for blocking tasks to finish.
    struct ReleaseOnDrop(WriterLatch);

    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            release(&self.0);
        }
    }

    fn blocking_writer(
        entered: mpsc::Sender<()>,
        latch: WriterLatch,
    ) -> NotificationSettingsWriter {
        Arc::new(move |edit| {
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
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)?;
            Ok(saved)
        })
    }

    async fn wait_until(cx: &TestAppContext, mut condition: impl FnMut(&TestAppContext) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition(cx) {
            assert!(Instant::now() < deadline, "timed out waiting for the save");
            cx.executor().timer(Duration::from_millis(10)).await;
        }
    }

    fn every_field() -> NotificationSettingsEdit {
        NotificationSettingsEdit {
            notifications_enabled: Some(false),
            notify_sound: Some(false),
            notify_sound_name: Some("chime".to_string()),
            notify_sound_file: Some("bell.wav".to_string()),
            toast_max_visible: Some(2),
            notify_command_finished: Some(false),
            notify_command_min_secs: Some(45),
            notify_terminal_requests: Some(false),
            notify_agent_waiting: Some(false),
            notify_agent_done: Some(false),
            agent_config_dirs: Some(dirs(&[("codex", "D:\\codex"), ("pi", "  ")])),
            bell_style: Some("sound".to_string()),
            bell_notify: Some(true),
        }
    }

    #[gpui_kit::test]
    async fn an_accepted_save_publishes_the_snapshot_and_the_event(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);

        let result = save(cx, &state, every_field()).await;

        assert!(result.is_ok(), "the save succeeds: {result:?}");
        assert_eq!(writes.lock().expect("notification writes").len(), 1);
        let config = saved(cx, &state);
        assert!(!config.notifications_enabled);
        assert!(!config.notify_sound);
        assert_eq!(config.notify_sound_name, "chime");
        assert_eq!(config.notify_sound_file, "bell.wav");
        assert_eq!(config.toast_max_visible, 2);
        assert!(!config.notify_command_finished);
        assert_eq!(config.notify_command_min_secs, 45);
        assert!(!config.notify_terminal_requests);
        assert!(!config.notify_agent_waiting);
        assert!(!config.notify_agent_done);
        assert_eq!(config.agent_config_dirs, dirs(&[("codex", "D:\\codex")]));
        assert_eq!(config.bell_style, "sound");
        assert!(config.bell_notify);
        assert_eq!(events.load(Ordering::SeqCst), 1);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn the_saved_numbers_are_the_clamped_ones(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                toast_max_visible: Some(TOAST_MAX_VISIBLE_RANGE.end() + 1),
                notify_command_min_secs: Some(NOTIFY_COMMAND_MIN_SECS_RANGE.end() + 1),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok(), "the clamped edit is accepted: {result:?}");
        let config = saved(cx, &state);
        assert_eq!(config.toast_max_visible, *TOAST_MAX_VISIBLE_RANGE.end());
        assert_eq!(
            config.notify_command_min_secs,
            *NOTIFY_COMMAND_MIN_SECS_RANGE.end()
        );
        assert_eq!(events.load(Ordering::SeqCst), 1);
    }

    #[gpui_kit::test]
    async fn an_unknown_sound_name_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: NotificationSettingsWriter = Arc::new(move |edit| {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)?;
            Ok(saved)
        });
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notify_sound_name: Some("trumpet".to_string()),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        let error = result.expect_err("an unknown sound is refused");
        assert!(error.contains("trumpet"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert_eq!(
            saved(cx, &state).notify_sound_name,
            AppConfig::default().notify_sound_name
        );
        assert_eq!(events.load(Ordering::SeqCst), 0);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn an_unknown_bell_style_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: NotificationSettingsWriter = Arc::new(move |edit| {
            counted.fetch_add(1, Ordering::SeqCst);
            let mut saved = AppConfig::default();
            edit.apply_to_config(&mut saved)?;
            Ok(saved)
        });
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                bell_style: Some("flash".to_string()),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        let error = result.expect_err("an unknown bell style is refused");
        assert!(error.contains("flash"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert_eq!(
            saved(cx, &state).bell_style,
            AppConfig::default().bell_style
        );
        assert_eq!(events.load(Ordering::SeqCst), 0);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_write_keeps_the_snapshot_and_publishes_no_event(cx: &mut TestAppContext) {
        let writer: NotificationSettingsWriter = Arc::new(|_| Err("disk is full".to_string()));
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notifications_enabled: Some(false),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result.err(), Some("disk is full".to_string()));
        assert!(saved(cx, &state).notifications_enabled);
        assert_eq!(events.load(Ordering::SeqCst), 0);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_second_save_is_refused_while_the_first_is_pending(cx: &mut TestAppContext) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
        let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            blocking_writer(entered_tx, Arc::clone(&latch)),
        );
        let events = subscribe(cx, &state);

        let first = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notifications_enabled: Some(false),
                ..NotificationSettingsEdit::default()
            },
        );
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        let second = save(
            cx,
            &state,
            NotificationSettingsEdit {
                bell_notify: Some(true),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        assert!(
            second
                .as_ref()
                .is_err_and(|error| error.contains("already in progress")),
            "a second edit waits for the first: {second:?}"
        );
        // Both fields keep their saved defaults while the first write runs.
        assert!(saved(cx, &state).notifications_enabled);
        assert!(!saved(cx, &state).bell_notify);
        assert_eq!(events.load(Ordering::SeqCst), 0);

        release(&latch);
        assert!(first.await.is_ok());
        wait_until(cx, |cx| !pending(cx, &state)).await;
        assert!(!saved(cx, &state).notifications_enabled);
        assert_eq!(events.load(Ordering::SeqCst), 1);
        drop(release_on_drop);
    }

    #[gpui_kit::test]
    async fn an_unchanged_edit_skips_the_write_and_the_event(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notifications_enabled: Some(AppConfig::default().notifications_enabled),
                bell_style: Some(AppConfig::default().bell_style),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok());
        assert!(writes.lock().expect("notification writes").is_empty());
        assert_eq!(events.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    async fn a_dropped_waiter_still_commits_and_releases_pending(cx: &mut TestAppContext) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
        let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            blocking_writer(entered_tx, Arc::clone(&latch)),
        );

        let first = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notify_agent_waiting: Some(false),
                ..NotificationSettingsEdit::default()
            },
        );
        drop(first);
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        release(&latch);
        wait_until(cx, |cx| !pending(cx, &state)).await;

        assert!(!saved(cx, &state).notify_agent_waiting);
        drop(release_on_drop);
    }

    #[gpui_kit::test]
    async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            Arc::new(|_| Ok(AppConfig::default())),
        );
        cx.update(|cx| {
            state.update(cx, |state, _| {
                state.set_notification_settings_writer(recording_writer(Arc::clone(&writes)));
            });
        });

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                notify_agent_done: Some(false),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(writes.lock().expect("notification writes").len(), 1);
        assert!(!saved(cx, &state).notify_agent_done);
    }

    #[gpui_kit::test]
    async fn the_saved_configuration_is_reported_to_the_caller(cx: &mut TestAppContext) {
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            Arc::new(|_| Ok(AppConfig::default())),
        );

        let result = save(
            cx,
            &state,
            NotificationSettingsEdit {
                toast_max_visible: Some(4),
                ..NotificationSettingsEdit::default()
            },
        )
        .await;

        let reported = result.expect("the save reports the configuration");
        // The writer's snapshot wins, so a caller that needs what the file
        // holds never has to re-read it.
        assert_eq!(
            reported.toast_max_visible,
            AppConfig::default().toast_max_visible
        );
        assert_eq!(saved(cx, &state).toast_max_visible, 4);
    }
}
