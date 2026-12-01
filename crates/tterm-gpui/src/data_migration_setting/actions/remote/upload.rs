//! Saving the WebDAV form and uploading a backup from it.
//!
//! The Tauri panel saves first and uploads second. A save that fails keeps the
//! draft so the user can verify or retry, and only a saved form refreshes the
//! status and clears the password fields. The remote list refreshes after every
//! saved form, even when the upload fails, because the upload records its time
//! or error in the settings. A locked upload is the exception: it keeps the
//! upload retry instead of replacing it with a passive list refresh.

use gpui_kit::{Context, Window};
use tterm_core::backup::remote::WebDavBackupStatus;
use tterm_core::backup::remote::WebDavUploadResult;
use tterm_core::backup::remote::service as remote_service;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use crate::data_migration_setting::vault::{VaultRetry, is_vault_locked_error};
use crate::data_migration_setting::{BusyAction, DataMigrationSetting, VerificationRetry};

/// The completed steps of one upload, when the settings were saved.
struct UploadRun {
    saved: WebDavBackupStatus,
    upload: Result<Option<WebDavUploadResult>, String>,
    status: Result<WebDavBackupStatus, String>,
}

/// The messages the page shows after the upload step finishes.
#[derive(Debug, Default, PartialEq, Eq)]
struct UploadFeedback {
    notice: Option<String>,
    error: Option<String>,
}

impl DataMigrationSetting {
    pub(crate) fn upload_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        // A form that cannot be saved keeps the user's edits.
        let (settings, password, backup_password) = match self.webdav_save_form(cx) {
            Ok(form) => form,
            Err(error) => {
                self.set_error(error, cx);
                return;
            }
        };
        self.busy = Some(BusyAction::UploadWebDav);
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            // Only a successful save refreshes the status or starts an upload.
            let saved = remote_service::save_webdav_backup_settings(
                settings,
                password,
                backup_password,
                &secrets,
            )
            .await?;
            let upload = remote_service::run_webdav_backup(app_version, None, true, &secrets).await;
            let status = remote_service::get_webdav_backup_status(&secrets).await;
            Ok(UploadRun {
                saved,
                upload,
                status,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    let run = match result {
                        Ok(run) => run,
                        Err(error) => {
                            if !this.handle_verification_error(
                                &error,
                                VerificationRetry::UploadWebDav,
                                window,
                                cx,
                            ) {
                                let title = this.text(cx, keys::DATA_MIGRATION_WEBDAV_SAVE_FAILED);
                                this.set_error(format!("{title}: {error}"), cx);
                            }
                            return;
                        }
                    };
                    this.apply_webdav_status(run.saved, window, cx);
                    this.clear_webdav_passwords(window, cx);
                    if let Ok(status) = run.status {
                        this.apply_webdav_status(status, window, cx);
                    }
                    // A saved form whose upload hit the vault lock keeps the
                    // upload as the retry. A passive list refresh here would
                    // replace it with ListRemoteBackups, and reporting the
                    // lock as an ordinary upload failure would lose it too.
                    if let Some((error, retry)) = upload_locked_retry(&run.upload) {
                        this.handle_vault_locked_error(error, retry, window, cx);
                        cx.notify();
                        return;
                    }
                    let summary = match &run.upload {
                        Ok(Some(upload)) => this.translated(
                            cx,
                            keys::DATA_MIGRATION_EXPORT_SUMMARY,
                            &[
                                (
                                    "profiles",
                                    ArgumentValue::Number(upload.profile_count as f64),
                                ),
                                (
                                    "commands",
                                    ArgumentValue::Number(upload.command_count as f64),
                                ),
                                ("secrets", ArgumentValue::Number(upload.secret_count as f64)),
                            ],
                        ),
                        _ => String::new(),
                    };
                    let feedback = upload_feedback(
                        run.upload,
                        summary,
                        &this.text(cx, keys::DATA_MIGRATION_WEBDAV_UPLOAD_SUCCESS),
                        &this.text(cx, keys::DATA_MIGRATION_WEBDAV_PRUNE_FAILED),
                        &this.text(cx, keys::DATA_MIGRATION_WEBDAV_UPLOAD_FAILED),
                    );
                    this.notice = feedback.notice;
                    this.error = feedback.error;
                    cx.notify();
                    // The upload may have failed, but the saved form means the
                    // list still has to show the new attempt.
                    this.load_remote_backups(window, cx);
                });
            });
        })
        .detach();
    }
}

/// The explicit unlock retry an upload result requires when it reported a lock.
///
/// The save already succeeded, so the lock belongs to the upload step alone
/// and must keep `UploadWebDav` rather than the list's passive retry.
fn upload_locked_retry(
    result: &Result<Option<WebDavUploadResult>, String>,
) -> Option<(&str, VaultRetry)> {
    match result {
        Err(error) if is_vault_locked_error(error) => {
            Some((error.as_str(), VaultRetry::UploadWebDav))
        }
        _ => None,
    }
}

/// Turns the upload result into the success and prune messages shown together.
fn upload_feedback(
    result: Result<Option<WebDavUploadResult>, String>,
    summary: String,
    success_title: &str,
    prune_title: &str,
    failure_title: &str,
) -> UploadFeedback {
    match result {
        Ok(Some(upload)) => UploadFeedback {
            notice: Some(format!("{success_title}: {summary}")),
            error: upload
                .prune_error
                .map(|error| format!("{prune_title}: {error}")),
        },
        // A skipped upload is not a success.
        Ok(None) => UploadFeedback::default(),
        Err(error) => UploadFeedback {
            notice: None,
            error: Some(format!("{failure_title}: {error}")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_migration_setting::vault::VAULT_LOCKED;

    fn upload(prune_error: Option<&str>) -> WebDavUploadResult {
        WebDavUploadResult {
            file_name: "backup.tterm-backup".to_string(),
            size_bytes: 1024,
            profile_count: 3,
            command_count: 2,
            secret_count: 1,
            prune_error: prune_error.map(str::to_string),
        }
    }

    #[test]
    fn a_successful_upload_reports_the_export_counts() {
        let feedback = upload_feedback(
            Ok(Some(upload(None))),
            "3 profiles, 2 commands, and 1 credential included.".to_string(),
            "Backup uploaded",
            "Could not delete old remote backups",
            "WebDAV upload failed",
        );

        assert_eq!(
            feedback.notice.as_deref(),
            Some("Backup uploaded: 3 profiles, 2 commands, and 1 credential included.")
        );
        assert_eq!(feedback.error, None);
    }

    #[test]
    fn a_prune_failure_stays_visible_beside_the_success() {
        let feedback = upload_feedback(
            Ok(Some(upload(Some("the server refused the delete")))),
            "3 profiles, 2 commands, and 1 credential included.".to_string(),
            "Backup uploaded",
            "Could not delete old remote backups",
            "WebDAV upload failed",
        );

        assert_eq!(
            feedback.notice.as_deref(),
            Some("Backup uploaded: 3 profiles, 2 commands, and 1 credential included.")
        );
        assert_eq!(
            feedback.error.as_deref(),
            Some("Could not delete old remote backups: the server refused the delete")
        );
    }

    #[test]
    fn a_skipped_upload_reports_no_success() {
        let feedback = upload_feedback(
            Ok(None),
            "3 profiles, 2 commands, and 1 credential included.".to_string(),
            "Backup uploaded",
            "Could not delete old remote backups",
            "WebDAV upload failed",
        );

        assert_eq!(feedback, UploadFeedback::default());
    }

    #[test]
    fn a_locked_upload_keeps_the_upload_retry() {
        let locked = format!("Backup failed: {VAULT_LOCKED}");
        let failed = Err(locked.clone());

        let Some((error, retry)) = upload_locked_retry(&failed) else {
            panic!("a locked upload must enter the unlock path");
        };

        assert_eq!(error, locked);
        assert_eq!(retry, VaultRetry::UploadWebDav);
        assert_eq!(
            upload_locked_retry(&Err("the server is offline".to_string())),
            None
        );
        assert_eq!(upload_locked_retry(&Ok(None)), None);
        assert_eq!(upload_locked_retry(&Ok(Some(upload(None)))), None);
    }

    #[test]
    fn an_upload_failure_reports_only_the_failure() {
        let feedback = upload_feedback(
            Err("the server is offline".to_string()),
            "3 profiles, 2 commands, and 1 credential included.".to_string(),
            "Backup uploaded",
            "Could not delete old remote backups",
            "WebDAV upload failed",
        );

        assert_eq!(feedback.notice, None);
        assert_eq!(
            feedback.error.as_deref(),
            Some("WebDAV upload failed: the server is offline")
        );
    }
}
