//! Saving the Keyboard Shortcuts page's overrides and publishing them to every
//! surface that renders a shortcut.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`KeymapChanged`] are
//! published after the file accepted the edit, because a failed write must not
//! make the window route chords the next launch will not load.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::keymap::KeymapConfig;
use tterm_core::config::keymap_file::normalize_persisted_keymap;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const KEYMAP_SAVER_STOPPED: &str =
    "The keyboard shortcut saver stopped before it reported a result.";

/// Writes the complete keymap override list through the shared core path.
///
/// The core writer replaces only the `keymap` field of the latest config file,
/// so a setting another client changed just before the save survives it.
pub(crate) type KeymapWriter =
    Arc<dyn Fn(&KeymapConfig) -> Result<KeymapConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted a keymap change.
///
/// A window's keymap router reloads its chord index from this event, so an
/// edit reaches the next keydown without restarting the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeymapChanged {
    /// The overrides the file now holds, normalized as a load normalizes them.
    pub keymap: KeymapConfig,
}

impl EventEmitter<KeymapChanged> for ConfigState {}

impl ConfigState {
    /// Saves the complete keymap override list.
    ///
    /// The edit is normalized with the shared persisted-keymap rules, so an
    /// invalid chord or an unknown action never reaches the file and the
    /// snapshot always holds what the next launch will load. An edit that
    /// changes nothing skips the write. The snapshot and [`KeymapChanged`] are
    /// published only after the strict config file write succeeds, so a failed
    /// write leaves the current bindings in place and can be retried. A second
    /// edit is refused while any setting save is pending. Dropping the returned
    /// task still lets the write finish and releases the pending state.
    pub fn save_keymap(
        &mut self,
        keymap: KeymapConfig,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let requested = normalize_persisted_keymap(&keymap);
        if requested == self.config.keymap {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.keymap_writer);
        let runtime = self.runtime.clone();
        let written = requested;
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(&written)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(keymap_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let published = saved.clone();
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.keymap = saved;
                        cx.emit(KeymapChanged { keymap: published });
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
                .unwrap_or_else(|_| Err(keymap_saver_stopped()))
        })
    }

    /// Creates the state with a keymap writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_keymap_writer(
        config: tterm_core::config::AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: KeymapWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.set_keymap_writer(writer);
        state
    }

    /// Replaces the keymap writer of a state built through another harness, so
    /// a test can observe the write without touching the user's config.
    #[cfg(test)]
    pub(crate) fn set_keymap_writer(&mut self, writer: KeymapWriter) {
        self.keymap_writer = writer;
    }
}

/// The writer a state created outside production uses: it normalizes the edit
/// the way a save does and reports it back without touching a config file.
pub(super) fn normalized_keymap_writer() -> KeymapWriter {
    Arc::new(|keymap| Ok(normalize_persisted_keymap(keymap)))
}

fn keymap_saver_stopped() -> String {
    KEYMAP_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::Duration;

    use gpui_kit::{AppContext, Entity, Task, TestAppContext};

    use super::{ConfigState, KeymapChanged, KeymapWriter};
    use tterm_core::config::AppConfig;
    use tterm_core::config::keymap::KeymapConfig;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn keymap(bindings: &[(&str, Option<&[&str]>)]) -> KeymapConfig {
        KeymapConfig {
            bindings: bindings
                .iter()
                .map(|(action, chords)| {
                    (
                        (*action).to_string(),
                        chords.map(|chords| {
                            chords.iter().map(|chord| (*chord).to_string()).collect()
                        }),
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        }
    }

    fn state(
        cx: &mut TestAppContext,
        config: AppConfig,
        writer: KeymapWriter,
    ) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let state = cx.new(|_| ConfigState::with_keymap_writer(config, runtime.handle(), writer));
        (runtime, state)
    }

    fn recording_writer(writes: Arc<Mutex<Vec<KeymapConfig>>>) -> KeymapWriter {
        Arc::new(move |keymap| {
            writes.lock().expect("keymap writes").push(keymap.clone());
            Ok(keymap.clone())
        })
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

    /// A writer that reports when it entered and holds the save until released.
    fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> KeymapWriter {
        Arc::new(move |keymap| {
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
            Ok(keymap.clone())
        })
    }

    fn subscribe(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
    ) -> Arc<Mutex<Vec<KeymapConfig>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&events);
        cx.update(|cx| {
            cx.subscribe(state, move |_, event: &KeymapChanged, _| {
                recorded
                    .lock()
                    .expect("keymap events")
                    .push(event.keymap.clone());
            })
            .detach();
        });
        events
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        keymap: KeymapConfig,
    ) -> Task<Result<(), String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_keymap(keymap, cx)))
    }

    fn pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    async fn wait_until(cx: &TestAppContext, mut condition: impl FnMut(&TestAppContext) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !condition(cx) {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for the save"
            );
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
        let edit = keymap(&[("terminal.find", Some(&["mod+j"]))]);

        assert_eq!(save(cx, &state, edit.clone()).await, Ok(()));

        assert_eq!(cx.read(|app| state.read(app).config().keymap.clone()), edit);
        assert_eq!(*writes.lock().expect("keymap writes"), vec![edit.clone()]);
        assert_eq!(*events.lock().expect("keymap events"), [edit]);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn an_unchanged_keymap_skips_the_write(cx: &mut TestAppContext) {
        let saved = keymap(&[("editor.save", Some(&["mod+k"]))]);
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig {
                keymap: saved.clone(),
                ..AppConfig::default()
            },
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);

        assert_eq!(save(cx, &state, saved).await, Ok(()));

        assert!(writes.lock().expect("keymap writes").is_empty());
        assert!(events.lock().expect("keymap events").is_empty());
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_save_keeps_the_snapshot_and_publishes_no_event(cx: &mut TestAppContext) {
        let writer: KeymapWriter = Arc::new(|_| Err("disk is full".to_string()));
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);
        let edit = keymap(&[("terminal.find", Some(&["mod+j"]))]);

        assert_eq!(
            save(cx, &state, edit).await,
            Err("disk is full".to_string())
        );

        assert_eq!(
            cx.read(|app| state.read(app).config().keymap.clone()),
            KeymapConfig::default()
        );
        assert!(events.lock().expect("keymap events").is_empty());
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
        let first = save(cx, &state, keymap(&[("terminal.find", Some(&["mod+j"]))]));
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        let second = save(cx, &state, keymap(&[("editor.save", Some(&["mod+k"]))])).await;

        assert!(
            second
                .as_ref()
                .is_err_and(|error| error.contains("already in progress")),
            "a second edit waits for the first: {second:?}"
        );
        assert_eq!(
            cx.read(|app| state.read(app).config().keymap.clone()),
            KeymapConfig::default(),
            "a refused edit leaves the snapshot alone"
        );
        assert!(events.lock().expect("keymap events").is_empty());

        release(&latch);
        assert_eq!(first.await, Ok(()));
        assert_eq!(
            cx.read(|app| state.read(app).config().keymap.clone()),
            keymap(&[("terminal.find", Some(&["mod+j"]))])
        );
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
        let edit = keymap(&[("editor.save", Some(&["mod+k"]))]);

        let first = save(cx, &state, edit.clone());
        drop(first);
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        release(&latch);
        wait_until(cx, |cx| !pending(cx, &state)).await;

        assert_eq!(cx.read(|app| state.read(app).config().keymap.clone()), edit);
        drop(release_on_drop);
    }
}
