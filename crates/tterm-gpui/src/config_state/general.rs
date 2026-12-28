//! Saving the General settings page's choices and publishing a language
//! change to every open surface.
//!
//! The strict config write runs on the shared core blocking worker, so the UI
//! thread only queues the edit. The snapshot and [`LanguageChanged`] are
//! published after the file accepted the edit, because a failed write must not
//! change the language the window renders.

use std::sync::Arc;

use gpui_kit::{AsyncApp, Context, Entity, EventEmitter, Task};
use tterm_core::config::AppConfig;
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::core::blocking::run_blocking;
use tterm_core::i18n::language::Language;
use tterm_core::sftp::view::transfer::TransferDirectionPreference;

use super::ConfigState;
use super::errors::pending_save_error;
#[cfg(test)]
use super::isolated_writers::echo_local_shells_writer;

const GENERAL_SETTINGS_SAVER_STOPPED: &str =
    "The General settings saver stopped before it reported a result.";

/// Writes one General settings edit through the shared core path.
///
/// The edit only sets the fields the page changed, so the core writer leaves
/// every other key of the config file as it is.
pub(crate) type GeneralSettingsWriter =
    Arc<dyn Fn(&GeneralSettingsEdit) -> Result<(), String> + Send + Sync>;

/// Emitted after the strict config file accepted a General settings change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageChanged {
    /// The language the window and the shared catalogue switch to.
    pub language: Language,
}

impl EventEmitter<LanguageChanged> for ConfigState {}

impl ConfigState {
    /// Saves the General settings page's choices as one configuration edit.
    ///
    /// The edit is checked against a preview of the snapshot before the writer
    /// runs, so a refused value such as an unknown SFTP start directory writes
    /// nothing. An edit that changes none of the page's fields skips the write.
    /// The snapshot and [`LanguageChanged`] are published only after the strict
    /// config file write succeeds. A second edit is refused while any setting
    /// save is pending. Dropping the returned task still lets the write finish
    /// and releases the pending state.
    pub fn save_general_settings(
        &mut self,
        edit: GeneralSettingsEdit,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let mut preview = self.config.clone();
        if let Err(error) = edit.apply_to_config(&mut preview) {
            return Task::ready(Err(error));
        }
        if !general_fields_changed(&self.config, &preview) {
            return Task::ready(Ok(()));
        }
        let language = edit
            .language
            .filter(|_| preview.language != self.config.language);
        self.pending = true;

        let written = edit.clone();
        let writer = Arc::clone(&self.general_settings_writer);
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
                .unwrap_or_else(|_| Err(general_settings_saver_stopped()));
            let outcome = match result {
                Ok(()) => {
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        if let Err(error) = edit.apply_to_config(&mut state.config) {
                            // The preview accepted the same edit, so only a
                            // snapshot that changed under the save can fail.
                            eprintln!(
                                "tterm-gpui: failed to apply the saved general settings: {error}"
                            );
                        }
                        // Running transfers must adopt a new cap at once, the
                        // way the Tauri client applies it after its save.
                        tterm_core::sftp::internal::api::apply_bandwidth_limits(&state.config);
                        if let Some(language) = language {
                            cx.emit(LanguageChanged { language });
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
                .unwrap_or_else(|_| Err(general_settings_saver_stopped()))
        })
    }

    /// Saves the interface language, leaving every other General setting as the
    /// file already has it.
    ///
    /// The snapshot and [`LanguageChanged`] are published only after the strict
    /// config file write succeeds, so a failed write leaves the current
    /// language in place and can be retried.
    pub fn save_language(
        &mut self,
        language: Language,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.save_general_settings(
            GeneralSettingsEdit {
                language: Some(language),
                ..GeneralSettingsEdit::default()
            },
            cx,
        )
    }

    /// Creates the state with a General settings writer controlled by a test.
    #[cfg(test)]
    pub(crate) fn with_general_settings_writer(
        config: AppConfig,
        runtime: &tokio::runtime::Handle,
        writer: GeneralSettingsWriter,
    ) -> Self {
        let mut state = Self::with_writers(
            config,
            runtime,
            Arc::new(|_| Ok(())),
            Arc::new(|_| Ok(())),
            echo_local_shells_writer(),
        );
        state.general_settings_writer = writer;
        state
    }

    /// Replaces the General settings writer of a state built through another
    /// harness, so a test can observe the write without touching the config.
    #[cfg(test)]
    pub(crate) fn set_general_settings_writer(&mut self, writer: GeneralSettingsWriter) {
        self.general_settings_writer = writer;
    }
}

/// Whether any field the General settings page edits differs between two
/// snapshots. Every other key stays out of the comparison, so an edit that
/// normalizes to the stored value skips the write.
fn general_fields_changed(before: &AppConfig, after: &AppConfig) -> bool {
    before.language != after.language
        || before.startup_session_restore_mode != after.startup_session_restore_mode
        || before.restore_terminal_content != after.restore_terminal_content
        || before.resume_agent_sessions != after.resume_agent_sessions
        || before.sftp_start_directory != after.sftp_start_directory
        || before.sftp_paste_upload_enabled != after.sftp_paste_upload_enabled
        || before.sftp_external_upload != after.sftp_external_upload
        || before.sftp_transfer_parallelism != after.sftp_transfer_parallelism
        || before.sftp_max_concurrent_transfers != after.sftp_max_concurrent_transfers
        || before.sftp_transfer_direction_preference != after.sftp_transfer_direction_preference
        || before.sftp_upload_limit_kib != after.sftp_upload_limit_kib
        || before.sftp_download_limit_kib != after.sftp_download_limit_kib
        || before.sftp_delete_command_threshold != after.sftp_delete_command_threshold
        || before.sftp_external_editor != after.sftp_external_editor
        || before.zmodem_auto_detect_enabled != after.zmodem_auto_detect_enabled
        || before.zmodem_download_directory != after.zmodem_download_directory
        || before.background_throttling != after.background_throttling
        || before.tray_agent_animation != after.tray_agent_animation
}

/// Saves the transfer direction preference the user picked, coalescing a
/// rapid series of choices into the last one.
///
/// The preference reaches the scheduler before the file write, so running
/// transfers follow the newest choice. A save only starts once no other
/// settings save holds the state's pending guard, which refuses a second
/// save. The caller restores the scheduler and the panel when this fails.
pub(crate) async fn save_transfer_direction_preference(
    config: &Entity<ConfigState>,
    receiver: &mut tokio::sync::watch::Receiver<TransferDirectionPreference>,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    loop {
        while config.update(cx, |state, _| state.pending) {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(20))
                .await;
        }
        let requested = *receiver.borrow_and_update();
        // Running transfers adopt the choice before the write, so the
        // scheduler does not wait on the disk.
        tterm_core::sftp::internal::api::transfer_scheduler().set_direction_preference(requested);
        let edit = GeneralSettingsEdit {
            sftp_transfer_direction_preference: Some(requested.as_config_str().to_owned()),
            ..GeneralSettingsEdit::default()
        };
        let result = config
            .update(cx, |state, cx| state.save_general_settings(edit, cx))
            .await;
        if *receiver.borrow() == requested {
            return result;
        }
    }
}

fn general_settings_saver_stopped() -> String {
    GENERAL_SETTINGS_SAVER_STOPPED.to_string()
}

#[cfg(test)]
mod tests;
