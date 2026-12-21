//! Saving the Connection settings page's choices and publishing them to every
//! surface that reads a connection preference.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`ConnectionSettingsChanged`]
//! are published after the file accepted the edit, because a failed write must
//! not leave the session header or the monitor bar showing a value the next
//! launch will not load.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const CONNECTION_SETTINGS_SAVER_STOPPED: &str =
    "The Connection settings saver stopped before it reported a result.";

/// Writes one Connection settings edit through the shared core path.
///
/// The production writer is
/// [`tterm_core::config::connection_file::save_connection_settings`], which
/// applies [`tterm_core::config::connection_file::update_connection_settings`] to the
/// standard config file. The edit only sets the fields the page changed, so the
/// core writer leaves every other key of the file as it is.
pub(crate) type ConnectionSettingsWriter =
    Arc<dyn Fn(&ConnectionSettingsEdit) -> Result<AppConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted a Connection settings change.
///
/// A session header, the monitor bar and the sudo prompt matcher listen for it
/// to adopt the new reconnect limit, refresh interval, visible metrics or prompt
/// patterns, which a plain snapshot notification cannot distinguish from a save
/// that only moved another setting. Listeners read the values from
/// [`ConfigState::config`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectionSettingsChanged;

impl EventEmitter<ConnectionSettingsChanged> for ConfigState {}

impl ConfigState {
    /// Saves the Connection settings page's choices as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unknown predictive echo mode or an invalid sudo prompt
    /// pattern writes nothing. An edit that changes none of the page's fields
    /// skips the write. The snapshot and [`ConnectionSettingsChanged`] are
    /// published only after the strict config file write succeeds, so a failed
    /// write leaves the current choices in place and can be retried. A second
    /// edit is refused while any setting save is pending. Dropping the returned
    /// task still lets the write finish and releases the pending state.
    pub fn save_connection_settings(
        &mut self,
        edit: ConnectionSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<AppConfig, String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !connection_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(preview));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.connection_settings_writer);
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
                .unwrap_or_else(|_| Err(connection_settings_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved connection settings: {error}"
                            );
                        }
                        cx.emit(ConnectionSettingsChanged);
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
                .unwrap_or_else(|_| Err(connection_settings_saver_stopped()))
        })
    }

    /// Creates the state with a Connection settings writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_connection_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: ConnectionSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.connection_settings_writer = writer;
        state
    }

    /// Replaces the Connection settings writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_connection_settings_writer(&mut self, writer: ConnectionSettingsWriter) {
        self.connection_settings_writer = writer;
    }
}

/// Whether any field the Connection settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn connection_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.reconnect_enabled != after.reconnect_enabled
        || before.reconnect_max_attempts != after.reconnect_max_attempts
        || before.predictive_echo != after.predictive_echo
        || before.predictive_echo_threshold_ms != after.predictive_echo_threshold_ms
        || before.ssh_shell_integration != after.ssh_shell_integration
        || before.show_jump_host_connection_info != after.show_jump_host_connection_info
        || before.password_feedback != after.password_feedback
        || before.sudo_prompt_patterns != after.sudo_prompt_patterns
        || before.monitor_refresh_interval_secs != after.monitor_refresh_interval_secs
        || before.monitor_visible_metrics != after.monitor_visible_metrics
}

fn connection_settings_saver_stopped() -> String {
    CONNECTION_SETTINGS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::connection_file::ConnectionSettingsEdit;
    use tterm_core::config::limits::{
        PREDICTIVE_ECHO_THRESHOLD_MAX_MS, RECONNECT_MAX_ATTEMPTS_MAX,
    };
    use tterm_core::config::monitor_metrics::MonitorMetricId;

    use super::{ConfigState, ConnectionSettingsChanged, ConnectionSettingsWriter};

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
        writer: ConnectionSettingsWriter,
    ) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let state = cx.new(|_| {
            ConfigState::with_connection_settings_writer(config, runtime.handle(), writer)
        });
        (runtime, state)
    }

    fn recording_writer(
        writes: Arc<Mutex<Vec<ConnectionSettingsEdit>>>,
    ) -> ConnectionSettingsWriter {
        Arc::new(move |edit| {
            writes.lock().expect("connection writes").push(edit.clone());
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
            cx.subscribe(state, move |_, _: &ConnectionSettingsChanged, _| {
                recorded.fetch_add(1, Ordering::SeqCst);
            })
            .detach();
        });
        events
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        edit: ConnectionSettingsEdit,
    ) -> gpui_kit::Task<Result<AppConfig, String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_connection_settings(edit, cx)))
    }

    fn pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    fn saved(cx: &TestAppContext, state: &Entity<ConfigState>) -> AppConfig {
        cx.read(|app| state.read(app).config().clone())
    }

    fn patterns(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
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

    fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> ConnectionSettingsWriter {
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

    #[gpui_kit::test]
    async fn an_accepted_save_publishes_the_snapshot_and_the_event(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);
        let edit = ConnectionSettingsEdit {
            reconnect_enabled: Some(true),
            reconnect_max_attempts: Some(7),
            predictive_echo: Some("always".to_string()),
            predictive_echo_threshold_ms: Some(120),
            ssh_shell_integration: Some(false),
            show_jump_host_connection_info: Some(false),
            password_feedback: Some(true),
            sudo_prompt_patterns: Some(patterns(&["^\\[sudo\\] "])),
            monitor_refresh_interval_secs: Some(3),
            monitor_visible_metrics: Some(patterns(&["uptime", "cpu"])),
        };

        let result = save(cx, &state, edit.clone()).await;

        assert!(result.is_ok(), "the save succeeds: {result:?}");
        assert_eq!(writes.lock().expect("connection writes").len(), 1);
        let config = saved(cx, &state);
        assert!(config.reconnect_enabled);
        assert_eq!(config.reconnect_max_attempts, 7);
        assert_eq!(config.predictive_echo, "always");
        assert_eq!(config.predictive_echo_threshold_ms, 120);
        assert!(!config.ssh_shell_integration);
        assert!(!config.show_jump_host_connection_info);
        assert!(config.password_feedback);
        assert_eq!(config.sudo_prompt_patterns, patterns(&["^\\[sudo\\]"]));
        assert_eq!(config.monitor_refresh_interval_secs, 3);
        assert_eq!(
            config.monitor_visible_metrics,
            vec![
                MonitorMetricId::Uptime.as_str(),
                MonitorMetricId::Cpu.as_str()
            ]
        );
        assert_eq!(events.load(Ordering::SeqCst), 1);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn the_saved_values_are_the_clamped_ones(cx: &mut TestAppContext) {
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
            ConnectionSettingsEdit {
                reconnect_max_attempts: Some(RECONNECT_MAX_ATTEMPTS_MAX + 1),
                predictive_echo_threshold_ms: Some(PREDICTIVE_ECHO_THRESHOLD_MAX_MS + 1),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok(), "the clamped edit is accepted: {result:?}");
        let config = saved(cx, &state);
        assert_eq!(config.reconnect_max_attempts, RECONNECT_MAX_ATTEMPTS_MAX);
        assert_eq!(
            config.predictive_echo_threshold_ms,
            PREDICTIVE_ECHO_THRESHOLD_MAX_MS
        );
        assert_eq!(events.load(Ordering::SeqCst), 1);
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
            ConnectionSettingsEdit {
                reconnect_enabled: Some(AppConfig::default().reconnect_enabled),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok());
        assert!(writes.lock().expect("connection writes").is_empty());
        assert_eq!(events.load(Ordering::SeqCst), 0);
    }

    #[gpui_kit::test]
    async fn an_invalid_pattern_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: ConnectionSettingsWriter = Arc::new(move |edit| {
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
            ConnectionSettingsEdit {
                sudo_prompt_patterns: Some(patterns(&["([unclosed"])),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        let error = result.expect_err("an invalid pattern is refused");
        assert!(error.contains("([unclosed"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert!(saved(cx, &state).sudo_prompt_patterns.is_empty());
        assert_eq!(events.load(Ordering::SeqCst), 0);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_write_keeps_the_snapshot_and_publishes_no_event(cx: &mut TestAppContext) {
        let writer: ConnectionSettingsWriter = Arc::new(|_| Err("disk is full".to_string()));
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);

        let result = save(
            cx,
            &state,
            ConnectionSettingsEdit {
                reconnect_enabled: Some(false),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        assert_eq!(result.err(), Some("disk is full".to_string()));
        assert!(saved(cx, &state).reconnect_enabled);
        assert!(saved(cx, &state).sudo_prompt_patterns.is_empty());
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
            ConnectionSettingsEdit {
                reconnect_enabled: Some(false),
                ..ConnectionSettingsEdit::default()
            },
        );
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        let second = save(
            cx,
            &state,
            ConnectionSettingsEdit {
                password_feedback: Some(false),
                ..ConnectionSettingsEdit::default()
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
        assert!(saved(cx, &state).reconnect_enabled);
        assert!(saved(cx, &state).password_feedback);
        assert_eq!(events.load(Ordering::SeqCst), 0);

        release(&latch);
        assert!(first.await.is_ok());
        wait_until(cx, |cx| !pending(cx, &state)).await;
        assert!(!saved(cx, &state).reconnect_enabled);
        assert_eq!(events.load(Ordering::SeqCst), 1);
        drop(release_on_drop);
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
            ConnectionSettingsEdit {
                ssh_shell_integration: Some(false),
                ..ConnectionSettingsEdit::default()
            },
        );
        drop(first);
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        release(&latch);
        wait_until(cx, |cx| !pending(cx, &state)).await;

        assert!(!saved(cx, &state).ssh_shell_integration);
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
                state.set_connection_settings_writer(recording_writer(Arc::clone(&writes)));
            });
        });

        let result = save(
            cx,
            &state,
            ConnectionSettingsEdit {
                monitor_refresh_interval_secs: Some(10),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        assert!(result.is_ok());
        assert_eq!(writes.lock().expect("connection writes").len(), 1);
        assert_eq!(saved(cx, &state).monitor_refresh_interval_secs, 10);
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
            ConnectionSettingsEdit {
                reconnect_max_attempts: Some(12),
                ..ConnectionSettingsEdit::default()
            },
        )
        .await;

        let reported = result.expect("the save reports the configuration");
        // The writer's snapshot wins, so a caller that needs what the file
        // holds never has to re-read it.
        assert_eq!(reported.reconnect_max_attempts, 5);
        assert_eq!(saved(cx, &state).reconnect_max_attempts, 12);
    }
}
