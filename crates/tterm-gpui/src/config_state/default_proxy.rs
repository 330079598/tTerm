//! Saving which proxy this device connects through by default.

use std::sync::Arc;

use gpui_kit::{Context, Task};
#[cfg(test)]
use tterm_core::config::AppConfig;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::{DefaultProxyWriter, isolated_writers::echo_local_shells_writer};

const DEFAULT_PROXY_SAVER_STOPPED: &str =
    "The default proxy saver stopped before it reported a result.";

impl ConfigState {
    /// Creates the state with a default-proxy writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_default_proxy_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: DefaultProxyWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.default_proxy_writer = writer;
        state
    }

    /// Saves `id` as this device's default proxy, or no default when it is
    /// empty.
    ///
    /// The in-memory snapshot is updated only after the strict config file
    /// write succeeds, so a failed write leaves the current default in place
    /// and can be retried. Saving the default the file already holds skips
    /// the write. A second edit is refused while any setting save is pending.
    /// Dropping the returned task still lets the write finish and releases
    /// the pending state.
    pub fn save_default_proxy_id(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        if id == self.config.default_proxy_id {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.default_proxy_writer);
        let runtime = self.runtime.clone();
        let committed = id.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(id)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(default_proxy_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.default_proxy_id = committed;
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
                .unwrap_or_else(|_| Err(default_proxy_saver_stopped()))
        })
    }
}

fn default_proxy_saver_stopped() -> String {
    DEFAULT_PROXY_SAVER_STOPPED.to_string()
}
