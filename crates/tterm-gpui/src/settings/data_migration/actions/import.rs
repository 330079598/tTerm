use gpui_kit::{App, Context, PathPromptOptions, Window};
use tterm_core::backup::BackupImportOptions;
use tterm_core::backup::BackupInspectInput;
use tterm_core::backup::service as backup_service;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use super::super::{BusyAction, DataMigrationSetting, PendingConfirmation, VerificationRetry};

impl DataMigrationSetting {
    pub(crate) fn choose_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.text(cx, keys::DATA_MIGRATION_CHOOSE_BACKUP).into()),
        });
        let generation = self.generation;
        let is_open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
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
                    let path = path.to_string_lossy().into_owned();
                    this.confirmation = None;
                    this.import_source = None;
                    this.import_path = path.clone();
                    this.import_result = None;
                    this.inspect_result = None;
                    if let Some(inputs) = &this.inputs {
                        inputs.import_password.update(cx, |input, cx| {
                            input.set_value("", window, cx);
                        });
                    }
                    this.inspect(path, String::new(), false, None, window, cx);
                });
            });
        })
        .detach();
    }

    pub(crate) fn verify_import_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.import_path.is_empty() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.import_password.read(cx).value().to_string();
        if password.is_empty() {
            let error = self.text(cx, keys::DATA_MIGRATION_UNLOCK_BEFORE_IMPORT);
            self.set_error(error, cx);
            return;
        }
        let path = self.import_path.clone();
        let from_webdav = self.import_source.is_some();
        self.inspect(path, password, from_webdav, None, window, cx);
        if self.busy == Some(BusyAction::Inspect) {
            self.busy = Some(BusyAction::Verify);
            cx.notify();
        }
    }

    pub(crate) fn inspect(
        &mut self,
        path: String,
        password: String,
        use_webdav_password: bool,
        source_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::Inspect);
        self.error = None;
        self.notice = None;
        cx.notify();
        let input = BackupInspectInput {
            input_path: path,
            backup_password: (!password.is_empty()).then_some(password),
            use_webdav_password,
        };
        let secrets = self.services.shared.secrets.clone();

        let generation = self.generation;
        let is_open = self.open;
        let task =
            self.run_service(async move { backup_service::inspect_backup(input, &secrets).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(inspect) => {
                            this.selection = inspect.manifest.selection().clone();
                            this.inspect_result = Some(inspect);
                            this.notice = source_name.map(|name| {
                                let arguments = [("name", ArgumentValue::Text(&name))];
                                this.translated(
                                    cx,
                                    keys::DATA_MIGRATION_WEBDAV_RESTORE_BACKUP,
                                    &arguments,
                                )
                            });
                            this.error = None;
                            cx.notify();
                        }
                        Err(error) => {
                            this.inspect_result = None;
                            this.set_error(error, cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn request_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some()
            || self.import_path.is_empty()
            || self.inspect_result.is_none()
            || !self.selection_any()
        {
            return;
        }
        let needs_password = self
            .inspect_result
            .as_ref()
            .is_some_and(|inspect| inspect.requires_password && !inspect.password_verified);
        if needs_password {
            self.verify_import_password(window, cx);
            return;
        }
        self.request_confirmation(PendingConfirmation::Import, cx);
    }

    pub(crate) fn import_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.import_path.is_empty() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.import_password.read(cx).value().to_string();
        let input_path = self.import_path.clone();
        let refresh_password = (!password.is_empty()).then_some(password.clone());
        let refresh_from_webdav = self.import_source.is_some();
        let options = BackupImportOptions {
            selection: self.selection.clone(),
            backup_password: (!password.is_empty()).then_some(password),
            use_webdav_password: refresh_from_webdav,
            conflict_strategy: self.conflict_strategy.clone(),
        };
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        self.busy = Some(BusyAction::Import);
        self.confirmation = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;
        let workspace = self.workspace_imported.clone();
        let themes = options.selection.themes;
        let task = self.run_service(async move {
            // Serialize imports with the whole writer, including scrollback and the quit flush.
            let mut imported = workspace.lock().await;
            let result =
                backup_service::import_backup(app_version, input_path.clone(), options, &secrets)
                    .await?;
            *imported |= result.session_imported;
            drop(imported);
            let refreshed = {
                backup_service::inspect_backup(
                    BackupInspectInput {
                        input_path,
                        backup_password: refresh_password,
                        use_webdav_password: refresh_from_webdav,
                    },
                    &secrets,
                )
                .await
                .ok()
            };
            Ok((result, refreshed))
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
                        Ok((result, refreshed)) => {
                            let arguments = [
                                (
                                    "profiles",
                                    ArgumentValue::Number(result.profiles_imported as f64),
                                ),
                                (
                                    "commands",
                                    ArgumentValue::Number(result.commands_imported as f64),
                                ),
                                (
                                    "secrets",
                                    ArgumentValue::Number(result.secrets_imported as f64),
                                ),
                            ];
                            let summary = this.translated(
                                cx,
                                keys::DATA_MIGRATION_IMPORT_SUMMARY,
                                &arguments,
                            );
                            if themes && let Some(hook) = this.on_sync_applied.clone() {
                                hook(vec!["themes".into()], window, cx);
                            }
                            this.import_result = Some(result);
                            this.inspect_result = refreshed;
                            this.set_notice(summary, cx);
                            this.load_backup_management(window, cx);
                        }
                        Err(error) => {
                            if !this.handle_verification_error(
                                &error,
                                VerificationRetry::Import,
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

    pub(crate) fn set_conflict_strategy(&mut self, strategy: &'static str, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.conflict_strategy = strategy.to_string();
        if matches!(self.confirmation, Some(PendingConfirmation::Import)) {
            self.confirmation = None;
        }
        self.error = None;
        cx.notify();
    }

    pub(crate) fn import_confirmation_text(&self, cx: &App) -> Option<String> {
        matches!(
            self.confirmation.as_ref(),
            Some(PendingConfirmation::Import)
        )
        .then(|| {
            let mut text = self.text(cx, keys::DATA_MIGRATION_IMPORT_CONFIRM);
            if let Some(warning) = self.account_change_warning(cx) {
                text.push_str("\n\n");
                text.push_str(&warning);
            }
            text
        })
    }
}
