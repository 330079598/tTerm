//! Saving the behavior the window applies when the user closes it.

use std::sync::Arc;

use gpui_kit::{Context, Task};
use tterm_core::background::CloseBehavior;
use tterm_core::core::blocking::run_blocking;

use super::errors::pending_save_error;
use super::{CloseBehaviorChanged, ConfigState};

const CLOSE_BEHAVIOR_SAVER_STOPPED: &str =
    "The close behavior saver stopped before it reported a result.";

impl ConfigState {
    /// Saves the behavior the window applies when the user closes it.
    ///
    /// The in-memory snapshot and [`CloseBehaviorChanged`] are updated only
    /// after the strict config file write succeeds, so a failed write leaves
    /// the current behavior in place and can be retried. Saving the behavior
    /// the file already holds skips the write. A second edit is refused while
    /// any setting save is pending. Dropping the returned task still lets the
    /// write finish and releases the pending state.
    pub fn save_close_behavior(
        &mut self,
        behavior: CloseBehavior,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        if behavior.as_str() == self.config.close_behavior {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.close_behavior_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(behavior)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(close_behavior_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.close_behavior = behavior.as_str().to_owned();
                        cx.emit(CloseBehaviorChanged { behavior });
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
                .unwrap_or_else(|_| Err(close_behavior_saver_stopped()))
        })
    }
}

fn close_behavior_saver_stopped() -> String {
    CLOSE_BEHAVIOR_SAVER_STOPPED.to_string()
}
