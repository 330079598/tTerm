//! Saving the switch that shows an SSH session's jump-host route.

use std::sync::Arc;

use gpui_kit::{Context, Task};
#[cfg(test)]
use tterm_core::config::AppConfig;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
#[cfg(test)]
use super::JumpHostInfoWriter;
use super::errors::pending_save_error;

const JUMP_HOST_INFO_SAVER_STOPPED: &str =
    "The jump-host notice saver stopped before it reported a result.";

impl ConfigState {
    /// Whether a ready SSH session through jump hosts shows its route.
    pub fn show_jump_host_connection_info(&self) -> bool {
        self.config.show_jump_host_connection_info
    }

    /// Saves whether a ready SSH session through jump hosts shows its route.
    ///
    /// The in-memory snapshot is updated only after the strict config file
    /// write succeeds, so a failed write leaves the current choice in place
    /// and can be retried. Saving the value the file already holds skips the
    /// write. A second edit is refused while any setting save is pending.
    /// Dropping the returned task still lets the write finish and releases
    /// the pending state. A successful save also emits
    /// [`super::connection::ConnectionSettingsChanged`], because the Connection
    /// page's edit writes the same stored field.
    pub fn save_show_jump_host_connection_info(
        &mut self,
        show: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        if show == self.config.show_jump_host_connection_info {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.jump_host_info_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(show)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(jump_host_info_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.show_jump_host_connection_info = show;
                        cx.emit(super::connection::ConnectionSettingsChanged);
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
                .unwrap_or_else(|_| Err(jump_host_info_saver_stopped()))
        })
    }

    /// Creates the state with a jump-host notice writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_jump_host_info_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: JumpHostInfoWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            super::isolated_writers::echo_local_shells_writer(),
        );
        state.jump_host_info_writer = writer;
        state
    }
}

fn jump_host_info_saver_stopped() -> String {
    JUMP_HOST_INFO_SAVER_STOPPED.to_string()
}
