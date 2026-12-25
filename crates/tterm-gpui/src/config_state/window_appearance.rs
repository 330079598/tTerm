//! Saving the Window Appearance and Pane Appearance settings page's choices.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`WindowAppearanceChanged`] are
//! published after the file accepted the edit, because a failed write must not
//! leave the window painting a blur, a scale or a pane dimming the next launch
//! will not load.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const WINDOW_APPEARANCE_SAVER_STOPPED: &str =
    "The Window Appearance settings saver stopped before it reported a result.";

/// Writes one Window Appearance and Pane Appearance edit through the shared
/// core path.
///
/// The edit only sets the fields the page changed, so the core writer leaves
/// every other key of the config file as it is.
pub(crate) type WindowAppearanceWriter =
    Arc<dyn Fn(&WindowAppearanceEdit) -> Result<(), String> + Send + Sync>;

/// Emitted after the strict config file accepted a Window Appearance change.
///
/// A window listens for it to rebuild its background blur, its interface scale
/// and its pane chrome, which a plain snapshot notification cannot distinguish
/// from a save that only moved another setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowAppearanceChanged;

impl EventEmitter<WindowAppearanceChanged> for ConfigState {}

impl ConfigState {
    /// Saves the Window Appearance and Pane Appearance settings page's choices
    /// as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unknown interface style, blur material or split layout
    /// writes nothing. An edit that changes none of the page's fields skips the
    /// write. The snapshot and [`WindowAppearanceChanged`] are published only
    /// after the strict config file write succeeds, so the window repaints a
    /// blur, an interface scale or a pane dimming only for values the next
    /// launch will load. A second edit is refused while any setting save is
    /// pending. Dropping the returned task still lets the write finish and
    /// releases the pending state.
    pub fn save_window_appearance(
        &mut self,
        edit: WindowAppearanceEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !window_appearance_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.window_appearance_writer);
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
                .unwrap_or_else(|_| Err(window_appearance_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved window appearance: {error}"
                            );
                        }
                        cx.emit(WindowAppearanceChanged);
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
                .unwrap_or_else(|_| Err(window_appearance_saver_stopped()))
        })
    }

    /// Creates the state with a Window Appearance writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_window_appearance_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: WindowAppearanceWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.window_appearance_writer = writer;
        state
    }

    /// Replaces the Window Appearance writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_window_appearance_writer(&mut self, writer: WindowAppearanceWriter) {
        self.window_appearance_writer = writer;
    }
}

/// Whether any field the Window Appearance settings page edits differs between
/// two snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn window_appearance_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.ui_scale_percent != after.ui_scale_percent
        || before.ui_style != after.ui_style
        || before.ui_island_gap != after.ui_island_gap
        || before.window_blur != after.window_blur
        || before.window_blur_cells != after.window_blur_cells
        || before.window_blur_material != after.window_blur_material
        || before.window_blur_radius != after.window_blur_radius
        || before.window_opacity_percent != after.window_opacity_percent
        || before.panes.show_headers != after.panes.show_headers
        || before.panes.dim_inactive_percent != after.panes.dim_inactive_percent
        || before.panes.templates != after.panes.templates
}

fn window_appearance_saver_stopped() -> String {
    WINDOW_APPEARANCE_SAVER_STOPPED.to_string()
}
