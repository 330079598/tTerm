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

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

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
/// snapshots: the width, the hover tooltip, the active tab indicator, whether
/// icons show, whether agent logos show, the per-shell icon choices, the agent
/// indicator and the title bar buttons. Every other key stays out of the
/// comparison, so an edit that normalizes to the stored value skips the write.
fn tab_appearance_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.tab_width_mode != after.tab_width_mode
        || before.tab_standard_width != after.tab_standard_width
        || before.tab_hover_tooltip != after.tab_hover_tooltip
        || before.tab_active_indicator != after.tab_active_indicator
        || before.tab_style != after.tab_style
        || before.tab_icons.enabled != after.tab_icons.enabled
        || before.tab_icons.agents != after.tab_icons.agents
        || before.tab_icons.shells != after.tab_icons.shells
        || before.tab_agent_indicator != after.tab_agent_indicator
        || before.titlebar_buttons != after.titlebar_buttons
}

fn tab_appearance_saver_stopped() -> String {
    TAB_APPEARANCE_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests;
