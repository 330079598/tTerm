//! Saving the Highlighting page's sets and publishing them to every terminal
//! view.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`KeywordHighlightChanged`]
//! are published after the file accepted the edit, because a failed write must
//! not make the window color output with rules the next launch will not load.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::keyword_highlight::KeywordHighlightConfig;
use tterm_core::config::keyword_highlight_file::normalize_persisted_highlight;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const KEYWORD_HIGHLIGHT_SAVER_STOPPED: &str =
    "The keyword highlight saver stopped before it reported a result.";

/// Writes the complete highlight configuration through the shared core path.
///
/// The core writer replaces only the `keyword_highlight` field of the latest
/// config file, so a setting another client changed just before the save
/// survives it.
pub(crate) type KeywordHighlightWriter =
    Arc<dyn Fn(&KeywordHighlightConfig) -> Result<KeywordHighlightConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted a highlight change.
///
/// A terminal view recompiles its rules from this event, so an edit reaches the
/// next frame without restarting the application.
#[derive(Clone, Debug, PartialEq)]
pub struct KeywordHighlightChanged {
    /// The configuration the file now holds, normalized as a load normalizes it.
    pub highlight: KeywordHighlightConfig,
}

impl EventEmitter<KeywordHighlightChanged> for ConfigState {}

impl ConfigState {
    /// Saves the complete keyword highlight configuration.
    ///
    /// The edit is normalized with the shared persisted-highlight rules, so a
    /// rule this version cannot use never reaches the file and the snapshot
    /// always holds what the next launch will load. An edit that changes
    /// nothing skips the write. The snapshot and [`KeywordHighlightChanged`]
    /// are published only after the strict config file write succeeds, so a
    /// failed write leaves the current rules in place and can be retried. A
    /// second edit is refused while any setting save is pending. Dropping the
    /// returned task still lets the write finish and releases the pending
    /// state.
    pub fn save_keyword_highlight(
        &mut self,
        config: KeywordHighlightConfig,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let requested = normalize_persisted_highlight(&config);
        if requested == self.config.keyword_highlight {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.keyword_highlight_writer);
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
                .unwrap_or_else(|_| Err(keyword_highlight_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let published = saved.clone();
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.keyword_highlight = saved;
                        cx.emit(KeywordHighlightChanged {
                            highlight: published,
                        });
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
                .unwrap_or_else(|_| Err(keyword_highlight_saver_stopped()))
        })
    }

    /// Creates the state with a highlight writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_keyword_highlight_writer(
        config: tterm_core::config::AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: KeywordHighlightWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.set_keyword_highlight_writer(writer);
        state
    }

    /// Replaces the highlight writer of a state built through another harness,
    /// so a test can observe the write without touching the user's config.
    #[cfg(test)]
    pub(crate) fn set_keyword_highlight_writer(&mut self, writer: KeywordHighlightWriter) {
        self.keyword_highlight_writer = writer;
    }
}

/// The writer a state created outside production uses: it normalizes the edit
/// the way a save does and reports it back without touching a config file.
pub(super) fn normalized_keyword_highlight_writer() -> KeywordHighlightWriter {
    Arc::new(|config| Ok(normalize_persisted_highlight(config)))
}

fn keyword_highlight_saver_stopped() -> String {
    KEYWORD_HIGHLIGHT_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::Duration;

    use gpui_kit::{AppContext, Entity, Task, TestAppContext};

    use super::{ConfigState, KeywordHighlightChanged, KeywordHighlightWriter};
    use tterm_core::config::AppConfig;
    use tterm_core::config::keyword_highlight::KeywordHighlightConfig;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn highlight(enabled: bool) -> KeywordHighlightConfig {
        KeywordHighlightConfig {
            enabled,
            ..KeywordHighlightConfig::default()
        }
    }

    fn state(
        cx: &mut TestAppContext,
        config: AppConfig,
        writer: KeywordHighlightWriter,
    ) -> (tokio::runtime::Runtime, Entity<ConfigState>) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let runtime = runtime();
        let state = cx
            .new(|_| ConfigState::with_keyword_highlight_writer(config, runtime.handle(), writer));
        (runtime, state)
    }

    fn recording_writer(writes: Arc<Mutex<Vec<KeywordHighlightConfig>>>) -> KeywordHighlightWriter {
        Arc::new(move |config| {
            writes
                .lock()
                .expect("highlight writes")
                .push(config.clone());
            Ok(config.clone())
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
    fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> KeywordHighlightWriter {
        Arc::new(move |config| {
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
            Ok(config.clone())
        })
    }

    fn subscribe(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
    ) -> Arc<Mutex<Vec<KeywordHighlightConfig>>> {
        let events = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&events);
        cx.update(|cx| {
            cx.subscribe(state, move |_, event: &KeywordHighlightChanged, _| {
                recorded
                    .lock()
                    .expect("highlight events")
                    .push(event.highlight.clone());
            })
            .detach();
        });
        events
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        config: KeywordHighlightConfig,
    ) -> Task<Result<(), String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_keyword_highlight(config, cx)))
    }

    fn pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    fn saved(cx: &TestAppContext, state: &Entity<ConfigState>) -> KeywordHighlightConfig {
        cx.read(|app| state.read(app).config().keyword_highlight.clone())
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
        let edit = highlight(false);

        assert_eq!(save(cx, &state, edit.clone()).await, Ok(()));

        assert_eq!(saved(cx, &state), edit);
        assert_eq!(
            *writes.lock().expect("highlight writes"),
            vec![edit.clone()]
        );
        assert_eq!(*events.lock().expect("highlight events"), [edit]);
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn an_unchanged_highlight_skips_the_write(cx: &mut TestAppContext) {
        let stored = KeywordHighlightConfig {
            alternate_screen: true,
            ..KeywordHighlightConfig::default()
        };
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig {
                keyword_highlight: stored.clone(),
                ..AppConfig::default()
            },
            recording_writer(Arc::clone(&writes)),
        );
        let events = subscribe(cx, &state);

        assert_eq!(save(cx, &state, stored).await, Ok(()));

        assert!(writes.lock().expect("highlight writes").is_empty());
        assert!(events.lock().expect("highlight events").is_empty());
        assert!(!pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_save_keeps_the_snapshot_and_publishes_no_event(cx: &mut TestAppContext) {
        let writer: KeywordHighlightWriter = Arc::new(|_| Err("disk is full".to_string()));
        let (_runtime, state) = state(cx, AppConfig::default(), writer);
        let events = subscribe(cx, &state);

        assert_eq!(
            save(cx, &state, highlight(false)).await,
            Err("disk is full".to_string())
        );

        assert_eq!(saved(cx, &state), KeywordHighlightConfig::default());
        assert!(events.lock().expect("highlight events").is_empty());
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
        let first = save(cx, &state, highlight(false));
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the writer entered its blocking section");

        let second = save(cx, &state, highlight(true)).await;

        assert!(
            second
                .as_ref()
                .is_err_and(|error| error.contains("already in progress")),
            "a second edit waits for the first: {second:?}"
        );
        assert_eq!(
            saved(cx, &state),
            KeywordHighlightConfig::default(),
            "a refused edit leaves the snapshot alone"
        );
        assert!(events.lock().expect("highlight events").is_empty());

        release(&latch);
        assert_eq!(first.await, Ok(()));
        assert_eq!(saved(cx, &state), highlight(false));
        drop(release_on_drop);
    }

    #[gpui_kit::test]
    async fn a_save_writes_the_normalized_configuration(cx: &mut TestAppContext) {
        let writes = Arc::new(Mutex::new(Vec::new()));
        let (_runtime, state) = state(
            cx,
            AppConfig::default(),
            recording_writer(Arc::clone(&writes)),
        );
        let edit = KeywordHighlightConfig {
            enabled: false,
            default_set: String::new(),
            ..KeywordHighlightConfig::default()
        };

        assert_eq!(save(cx, &state, edit).await, Ok(()));

        let written = writes.lock().expect("highlight writes")[0].clone();
        assert_eq!(written.default_set, "builtin");
        assert_eq!(saved(cx, &state), written);
    }
}
