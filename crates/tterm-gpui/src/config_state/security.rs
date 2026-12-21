//! Saving whether the master password is asked for on startup.

use std::sync::Arc;

use gpui_kit::{Context, Task};
#[cfg(test)]
use tterm_core::config::AppConfig;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::{PromptUnlockVaultWriter, isolated_writers::echo_local_shells_writer};

const PROMPT_UNLOCK_SAVER_STOPPED: &str =
    "The startup unlock prompt saver stopped before it reported a result.";

impl ConfigState {
    /// Whether this device asks for the master password on startup.
    pub fn prompt_unlock_vault_on_startup(&self) -> bool {
        self.config.prompt_unlock_vault_on_startup
    }

    /// Saves whether this device asks for the master password on startup.
    ///
    /// The in-memory snapshot is updated only after the strict config file
    /// write succeeds, so a failed write leaves the current choice in place
    /// and can be retried. Saving the value the file already holds skips the
    /// write. A second edit is refused while any setting save is pending.
    /// Dropping the returned task still lets the write finish and releases
    /// the pending state.
    pub fn save_prompt_unlock_vault_on_startup(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        if enabled == self.config.prompt_unlock_vault_on_startup {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let writer = Arc::clone(&self.prompt_unlock_vault_writer);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || writer(enabled)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(prompt_unlock_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.config.prompt_unlock_vault_on_startup = enabled;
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
                .unwrap_or_else(|_| Err(prompt_unlock_saver_stopped()))
        })
    }

    /// Creates the state with a startup prompt writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_prompt_unlock_vault_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: PromptUnlockVaultWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.prompt_unlock_vault_writer = writer;
        state
    }

    /// Replaces the startup prompt writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_prompt_unlock_vault_writer(&mut self, writer: PromptUnlockVaultWriter) {
        self.prompt_unlock_vault_writer = writer;
    }
}

fn prompt_unlock_saver_stopped() -> String {
    PROMPT_UNLOCK_SAVER_STOPPED.to_string()
}
