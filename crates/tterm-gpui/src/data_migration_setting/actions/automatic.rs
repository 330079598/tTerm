use gpui_kit::{App, Context, PathPromptOptions, Window};
use tterm_core::backup::service as backup_service;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;

use super::super::{BusyAction, DataMigrationSetting, PendingConfirmation};

impl DataMigrationSetting {
    pub(crate) fn choose_automatic_directory(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.text(cx, keys::DATA_MIGRATION_CHOOSE_DIRECTORY).into()),
        });
        let generation = self.generation;
        let is_open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    if let Some(automatic) = this.automatic.as_mut() {
                        automatic.directory = path.to_string_lossy().into_owned();
                        this.error = None;
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn save_automatic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let retention = inputs
            .automatic_retention
            .read(cx)
            .value()
            .trim()
            .to_string();
        let Ok(retention) = retention.parse::<u16>() else {
            let error = self.text(cx, keys::DATA_MIGRATION_RETENTION_INVALID);
            self.set_error(error, cx);
            return;
        };
        if !(1..=50).contains(&retention) {
            let error = self.text(cx, keys::DATA_MIGRATION_RETENTION_INVALID);
            self.set_error(error, cx);
            return;
        }
        let Some(mut settings) = self.automatic.clone() else {
            return;
        };
        settings.retention_count = retention;
        settings.selection.secrets = false;
        self.busy = Some(BusyAction::SaveAutomatic);
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;

        let task = self.run_service(async move {
            backup_service::save_automatic_backup_settings(settings).await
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
                        Ok(settings) => {
                            this.apply_automatic_settings(settings, window, cx);
                            let notice = this.text(cx, keys::DATA_MIGRATION_AUTOMATIC_SAVED);
                            this.set_notice(notice, cx);
                            this.load_backup_management(window, cx);
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn backup_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let retention = inputs
            .automatic_retention
            .read(cx)
            .value()
            .trim()
            .to_string();
        let Ok(retention) = retention.parse::<u16>() else {
            let error = self.text(cx, keys::DATA_MIGRATION_RETENTION_INVALID);
            self.set_error(error, cx);
            return;
        };
        if !(1..=50).contains(&retention) {
            let error = self.text(cx, keys::DATA_MIGRATION_RETENTION_INVALID);
            self.set_error(error, cx);
            return;
        }
        let Some(mut settings) = self.automatic.clone() else {
            return;
        };
        settings.retention_count = retention;
        settings.selection.secrets = false;
        self.busy = Some(BusyAction::BackupNow);
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();

        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            backup_service::save_automatic_backup_settings(settings).await?;
            backup_service::run_due_automatic_backup(app_version, None, true, &secrets)
                .await
                .map(|_| ())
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
                        Ok(()) => {
                            let notice = this.text(cx, keys::DATA_MIGRATION_BACKUP_NOW_SUCCESS);
                            this.set_notice(notice, cx);
                            this.load_backup_management(window, cx);
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn open_history_for_import(
        &mut self,
        path: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_view = super::super::MigrationView::Import;
        self.confirmation = None;
        self.import_source = None;
        self.import_path = path.clone();
        self.import_result = None;
        self.inspect_result = None;
        if let Some(inputs) = &self.inputs {
            inputs
                .import_password
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.inspect(path, String::new(), false, Some(name), window, cx);
    }

    pub(crate) fn request_delete_history(
        &mut self,
        path: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        self.request_confirmation(PendingConfirmation::DeleteHistory { path, name }, cx);
    }

    pub(crate) fn delete_history(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::DeleteHistory);
        self.confirmation = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let generation = self.generation;
        let is_open = self.open;

        let task = self
            .run_service(async move { backup_service::delete_backup_history_entry(path).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    this.busy = None;
                    match result {
                        Ok(_) => {
                            this.notice = None;
                            this.load_backup_management(window, cx);
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    pub(crate) fn history_confirmation_text(&self, cx: &App) -> Option<String> {
        let PendingConfirmation::DeleteHistory { name, .. } = self.confirmation.as_ref()? else {
            return None;
        };
        let arguments = [("name", ArgumentValue::Text(name))];
        Some(self.translated(cx, keys::DATA_MIGRATION_DELETE_BACKUP_CONFIRM, &arguments))
    }
}
