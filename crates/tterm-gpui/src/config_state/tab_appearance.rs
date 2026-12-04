//! Saving the Tab Appearance settings page's choices.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot is published after the file
//! accepted the edit, because a failed write must not leave the window painting
//! a width mode, a standard width or an icon choice the next launch will not
//! load.

use std::sync::Arc;

use gpui_kit::{Context, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::core::blocking::run_blocking;

#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;
use super::{ConfigState, pending_save_error};

const TAB_APPEARANCE_SAVER_STOPPED: &str =
    "The Tab Appearance settings saver stopped before it reported a result.";

/// Writes one Tab Appearance edit through the shared core path.
///
/// The edit only sets the fields the page changed, so the core writer leaves
/// every other key of the config file as it is.
pub(crate) type TabAppearanceWriter =
    Arc<dyn Fn(&TabAppearanceEdit) -> Result<(), String> + Send + Sync>;

impl ConfigState {
    /// Saves the Tab Appearance settings page's choices as one configuration
    /// edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unknown width mode writes nothing. An edit that changes none
    /// of the page's fields skips the write. The snapshot is published only
    /// after the strict config file write succeeds, so the window repaints the
    /// tab strip only for values the next launch will load. A second edit is
    /// refused while any setting save is pending. Dropping the returned task
    /// still lets the write finish and releases the pending state.
    pub fn save_tab_appearance(
        &mut self,
        edit: TabAppearanceEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !tab_appearance_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.tab_appearance_writer);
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
                .unwrap_or_else(|_| Err(tab_appearance_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved tab appearance: {error}"
                            );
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
                .unwrap_or_else(|_| Err(tab_appearance_saver_stopped()))
        })
    }

    /// Creates the state with a Tab Appearance writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_tab_appearance_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: TabAppearanceWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.tab_appearance_writer = writer;
        state
    }

    /// Replaces the Tab Appearance writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_tab_appearance_writer(&mut self, writer: TabAppearanceWriter) {
        self.tab_appearance_writer = writer;
    }
}

/// Whether any field the Tab Appearance settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn tab_appearance_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.tab_width_mode != after.tab_width_mode
        || before.tab_standard_width != after.tab_standard_width
        || before.tab_icons.enabled != after.tab_icons.enabled
}

fn tab_appearance_saver_stopped() -> String {
    TAB_APPEARANCE_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use gpui_kit::prelude::*;
    use gpui_kit::{Entity, TestAppContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::tab_appearance_file::TabAppearanceEdit;

    use super::{ConfigState, TabAppearanceWriter};

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test runtime")
    }

    fn values(cx: &TestAppContext, state: &Entity<ConfigState>) -> (String, u16, bool) {
        cx.read(|app| {
            let config = state.read(app).config();
            (
                config.tab_width_mode.clone(),
                config.tab_standard_width,
                config.tab_icons.enabled,
            )
        })
    }

    fn save_pending(cx: &TestAppContext, state: &Entity<ConfigState>) -> bool {
        cx.read(|app| state.read(app).is_save_pending())
    }

    fn edit(mode: &str, width: u16, icons: bool) -> TabAppearanceEdit {
        TabAppearanceEdit {
            tab_width_mode: Some(mode.to_string()),
            tab_standard_width: Some(width),
            tab_icons_enabled: Some(icons),
        }
    }

    fn recording_writer(writes: Arc<Mutex<Vec<TabAppearanceEdit>>>) -> TabAppearanceWriter {
        Arc::new(move |edit| {
            writes
                .lock()
                .expect("tab appearance writes")
                .push(edit.clone());
            Ok(())
        })
    }

    fn save(
        cx: &mut TestAppContext,
        state: &Entity<ConfigState>,
        edit: TabAppearanceEdit,
    ) -> gpui_kit::Task<Result<(), String>> {
        cx.update(|cx| state.update(cx, |state, cx| state.save_tab_appearance(edit, cx)))
    }

    type WriterLatch = Arc<(Mutex<bool>, Condvar)>;

    /// Releases a blocked writer when it drops, so a failed assertion cannot
    /// hang the Tokio runtime while it waits for blocking tasks to finish.
    struct ReleaseOnDrop(WriterLatch);

    impl Drop for ReleaseOnDrop {
        fn drop(&mut self) {
            release(&self.0);
        }
    }

    fn release(latch: &WriterLatch) {
        let (lock, condvar) = &**latch;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
    }

    fn blocking_writer(entered: mpsc::Sender<()>, latch: WriterLatch) -> TabAppearanceWriter {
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
    async fn saving_mode_width_and_icons_updates_the_snapshot(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_tab_appearance_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save(cx, &state, edit("standard", 180, false)).await;

        assert_eq!(result, Ok(()));
        assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
        let writes = writes.lock().expect("tab appearance writes");
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].tab_width_mode.as_deref(), Some("standard"));
        assert_eq!(writes[0].tab_standard_width, Some(180));
        assert_eq!(writes[0].tab_icons_enabled, Some(false));
        assert!(!save_pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn an_injected_writer_receives_the_edit(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    Arc::new(|_| Ok(())),
                )
            })
        });
        cx.update(|cx| {
            state.update(cx, |state, _| {
                state.set_tab_appearance_writer(recording_writer(Arc::clone(&writes)));
            });
        });
        cx.executor().allow_parking();

        let result = save(cx, &state, edit("standard", 180, false)).await;

        assert_eq!(result, Ok(()));
        assert_eq!(
            writes.lock().expect("tab appearance writes").len(),
            1,
            "the injected writer records the edit"
        );
        assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
    }

    #[gpui_kit::test]
    async fn saving_the_stored_choices_skips_the_write(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let writer = recording_writer(Arc::clone(&writes));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_tab_appearance_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save(cx, &state, edit("  Adaptive ", 120, true)).await;

        assert_eq!(result, Ok(()));
        assert!(
            writes.lock().expect("tab appearance writes").is_empty(),
            "an unchanged edit must not write"
        );
        assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
        assert!(!save_pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn an_unknown_mode_is_refused_before_the_writer_runs(cx: &mut TestAppContext) {
        let runtime = runtime();
        let writes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&writes);
        let writer: TabAppearanceWriter = Arc::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_tab_appearance_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save(cx, &state, edit("wide", 200, false)).await;

        let error = result.expect_err("an unknown width mode is refused");
        assert!(error.contains("wide"), "{error}");
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
        assert!(!save_pending(cx, &state));
    }

    #[gpui_kit::test]
    async fn a_failed_write_keeps_the_snapshot_and_remains_usable(cx: &mut TestAppContext) {
        let runtime = runtime();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&attempts);
        let writer: TabAppearanceWriter = Arc::new(move |_| {
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                Err("disk is full".to_string())
            } else {
                Ok(())
            }
        });
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_tab_appearance_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let result = save(cx, &state, edit("standard", 180, false)).await;

        assert_eq!(result, Err("disk is full".to_string()));
        assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));
        assert!(!save_pending(cx, &state));

        let result = save(cx, &state, edit("standard", 180, false)).await;

        assert_eq!(result, Ok(()));
        assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[gpui_kit::test]
    async fn refuses_an_overlapping_save_without_changing_the_choices(cx: &mut TestAppContext) {
        let runtime = runtime();
        let (entered_tx, entered_rx) = mpsc::channel();
        let latch: WriterLatch = Arc::new((Mutex::new(false), Condvar::new()));
        let release_on_drop = ReleaseOnDrop(Arc::clone(&latch));
        let writer = blocking_writer(entered_tx, Arc::clone(&latch));
        let state = cx.update(|cx| {
            cx.new(|_| {
                ConfigState::with_tab_appearance_writer(
                    AppConfig::default(),
                    runtime.handle(),
                    writer,
                )
            })
        });
        cx.executor().allow_parking();

        let first = save(cx, &state, edit("standard", 180, false));
        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the writer entered its blocking section");

        let second = save(cx, &state, edit("adaptive", 200, true)).await;

        assert!(second.is_err(), "a second edit waits for the first save");
        assert_eq!(values(cx, &state), ("adaptive".to_string(), 120, true));

        release(&latch);
        assert_eq!(first.await, Ok(()));
        wait_until(cx, |cx| !save_pending(cx, &state)).await;
        assert_eq!(values(cx, &state), ("standard".to_string(), 180, false));

        drop(release_on_drop);
    }
}
