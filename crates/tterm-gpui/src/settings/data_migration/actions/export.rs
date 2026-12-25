use gpui_kit::{Context, Window};
use tterm_core::backup::BackupExportOptions;
use tterm_core::backup::service as backup_service;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use super::super::{BusyAction, DataMigrationSetting, VerificationRetry};

impl DataMigrationSetting {
    pub(crate) fn choose_export_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.selection_any() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.export_password.read(cx).value().to_string();
        let confirmation = inputs.confirm_password.read(cx).value().to_string();
        if self.selection.secrets && password.chars().count() < 8 {
            let title = self.text(cx, keys::DATA_MIGRATION_PASSWORD_REQUIRED);
            let description = self.text(cx, keys::DATA_MIGRATION_PASSWORD_MINIMUM);
            self.set_error(format!("{title}: {description}"), cx);
            return;
        }
        if password != confirmation {
            let error = self.text(cx, keys::DATA_MIGRATION_PASSWORD_MISMATCH);
            self.set_error(error, cx);
            return;
        }
        let date = chrono::Utc::now().format("%Y-%m-%d");
        let suggested = format!("tTerm-backup-{date}.tterm-backup");
        let receiver = cx.prompt_for_new_path(&self.downloads_directory(), Some(&suggested));
        let generation = self.generation;
        let is_open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    this.export_backup(path, window, cx);
                });
            });
        })
        .detach();
    }

    pub(super) fn export_backup(
        &mut self,
        output_path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.export_password.read(cx).value().to_string();
        let options = BackupExportOptions {
            selection: self.selection.clone(),
            backup_password: (!password.is_empty()).then_some(password),
            frontend_state: None,
        };
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();

        let output_path = output_path.to_string_lossy().into_owned();
        let retry_path = std::path::PathBuf::from(&output_path);
        self.busy = Some(BusyAction::Export);
        self.export_result = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            backup_service::export_backup(app_version, output_path, options, &secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(result) => {
                            let arguments = [
                                (
                                    "profiles",
                                    ArgumentValue::Number(result.profile_count as f64),
                                ),
                                (
                                    "commands",
                                    ArgumentValue::Number(result.command_count as f64),
                                ),
                                ("secrets", ArgumentValue::Number(result.secret_count as f64)),
                            ];
                            let summary = this.translated(
                                cx,
                                keys::DATA_MIGRATION_EXPORT_SUMMARY,
                                &arguments,
                            );
                            this.export_result = Some(result);
                            this.set_notice(summary, cx);
                            if let Some(inputs) = &this.inputs {
                                inputs.export_password.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                                inputs.confirm_password.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                });
                            }
                            this.load_backup_management(window, cx);
                        }
                        Err(error) => {
                            if !this.handle_verification_error(
                                &error,
                                VerificationRetry::Export(retry_path),
                                window,
                                cx,
                            ) {
                                this.set_error(error, cx);
                            }
                        }
                    }
                });
            });
        })
        .detach();
    }
}
