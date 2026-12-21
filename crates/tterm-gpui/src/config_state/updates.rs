//! Saving the Updates settings page's choices and publishing them to every
//! surface that follows a release channel or a check schedule.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`UpdatesChanged`] are
//! published after the file accepted the edit, because a failed write must not
//! change the channel the updater follows or the interval it waits out.

use std::sync::Arc;

use gpui_kit::{Context, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::updates_file::UpdateSettingsEdit;
use tterm_core::core::blocking::run_blocking;

use super::ConfigState;
use super::errors::pending_save_error;

const UPDATE_SETTINGS_SAVER_STOPPED: &str =
    "The Updates settings saver stopped before it reported a result.";

/// Writes one Updates settings edit through the shared core path.
///
/// The production writer is
/// [`tterm_core::config::updates_file::save_update_settings`], which applies
/// [`UpdateSettingsEdit`] to the standard config file and returns the settings
/// the next launch loads. The edit only sets the fields the page changed, so
/// the core writer leaves every other key of the file as it is.
pub(crate) type UpdateSettingsWriter =
    Arc<dyn Fn(&UpdateSettingsEdit) -> Result<AppConfig, String> + Send + Sync>;

/// Emitted after the strict config file accepted an Updates settings change.
///
/// The updater listens for it to follow a new channel or schedule, which a
/// plain snapshot notification cannot distinguish from a save that only moved
/// another setting. Listeners read the values from [`ConfigState::config`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatesChanged {
    /// The release channel the file holds.
    pub update_channel: String,
    /// Whether a found update is downloaded without asking.
    pub auto_download_updates: bool,
    /// The automatic check interval the file holds.
    pub update_check_frequency: String,
}

impl EventEmitter<UpdatesChanged> for ConfigState {}

impl From<&AppConfig> for UpdatesChanged {
    fn from(config: &AppConfig) -> Self {
        Self {
            update_channel: config.update_channel.clone(),
            auto_download_updates: config.auto_download_updates,
            update_check_frequency: config.update_check_frequency.clone(),
        }
    }
}

impl ConfigState {
    /// Saves the Updates settings page's choices as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so an unknown channel or check frequency writes nothing. An edit
    /// that changes none of the page's fields skips the write. The snapshot and
    /// [`UpdatesChanged`] are published only after the strict config file write
    /// succeeds, so a failed write leaves the current choices in place and can
    /// be retried. A second edit is refused while any setting save is pending.
    /// Dropping the returned task still lets the write finish and releases the
    /// pending state.
    pub fn save_update_settings(
        &mut self,
        edit: UpdateSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !update_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.update_settings_writer);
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
                .unwrap_or_else(|_| Err(update_settings_saver_stopped()));
            let outcome = match result {
                Ok(_) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved update settings: {error}"
                            );
                        }
                        let changed = UpdatesChanged::from(&state.config);
                        cx.emit(changed);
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
                .unwrap_or_else(|_| Err(update_settings_saver_stopped()))
        })
    }

    /// Saves the release channel, leaving every other Updates setting as the
    /// file already has it.
    ///
    /// The snapshot and [`UpdatesChanged`] are published only after the strict
    /// config file write succeeds, so a failed write leaves the current channel
    /// in place and can be retried.
    pub fn save_update_channel(
        &mut self,
        channel: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.save_update_settings(
            UpdateSettingsEdit {
                update_channel: Some(channel),
                ..UpdateSettingsEdit::default()
            },
            cx,
        )
    }

    /// Saves whether a found update is downloaded in the background.
    pub fn save_auto_download_updates(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.save_update_settings(
            UpdateSettingsEdit {
                auto_download_updates: Some(enabled),
                ..UpdateSettingsEdit::default()
            },
            cx,
        )
    }

    /// Saves how often the client checks for an update on its own.
    pub fn save_update_check_frequency(
        &mut self,
        frequency: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.save_update_settings(
            UpdateSettingsEdit {
                update_check_frequency: Some(frequency),
                ..UpdateSettingsEdit::default()
            },
            cx,
        )
    }

    /// Creates the state with an Updates settings writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_update_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: UpdateSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writer(config, runtime, Arc::new(|_| Ok(())));
        state.update_settings_writer = writer;
        state
    }

    /// Replaces the Updates settings writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_update_settings_writer(&mut self, writer: UpdateSettingsWriter) {
        self.update_settings_writer = writer;
    }
}

/// Whether any field the Updates settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn update_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.update_channel != after.update_channel
        || before.auto_download_updates != after.auto_download_updates
        || before.update_check_frequency != after.update_check_frequency
}

fn update_settings_saver_stopped() -> String {
    UPDATE_SETTINGS_SAVER_STOPPED.to_string()
}

/// The writer the application saves Updates settings through.
pub(crate) fn production_update_settings_writer() -> UpdateSettingsWriter {
    Arc::new(tterm_core::config::updates_file::save_update_settings)
}

/// The writer a test or capture starts with: it reports the requested fields
/// without touching the user's config file.
pub(crate) fn isolated_update_settings_writer() -> UpdateSettingsWriter {
    Arc::new(|edit| {
        let mut config = AppConfig::default();
        edit.apply_to_config(&mut config)?;
        Ok(config)
    })
}

#[cfg(test)]
mod tests;
