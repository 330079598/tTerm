use gpui_kit::{App, Context, Window};
use tterm_core::backup::remote::service as remote_service;
use tterm_core::i18n::keys;

use super::super::webdav_form::{WebDavDraft, WebDavFormError};
use super::super::{BackupCategory, BusyAction, DataMigrationSetting, VerificationRetry};
use crate::settings::data_migration::vault::VaultRetry;

mod list;
mod upload;

impl DataMigrationSetting {
    pub(crate) fn set_webdav_frequency(&mut self, frequency: &'static str, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        if let Some(status) = self.webdav.as_mut() {
            status.settings.frequency = frequency.to_string();
            self.error = None;
            cx.notify();
        }
    }

    pub(crate) fn toggle_webdav_passwords(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.webdav_passwords_visible = !self.webdav_passwords_visible;
        let masked = !self.webdav_passwords_visible;
        if let Some(inputs) = &self.inputs {
            for input in [
                &inputs.webdav_password,
                &inputs.webdav_backup_password,
                &inputs.webdav_confirm_password,
            ] {
                input.update(cx, |input, cx| input.set_masked(masked, window, cx));
            }
        }
        cx.notify();
    }

    pub(crate) fn toggle_webdav_category(
        &mut self,
        category: BackupCategory,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(status) = self.webdav.as_mut() else {
            return;
        };
        let checked = !category.value(&status.settings.selection);
        category.set_with_dependencies(&mut status.settings.selection, checked);
        self.error = None;
        cx.notify();
    }

    fn webdav_draft(&self, cx: &App) -> Result<WebDavDraft, String> {
        let Some(inputs) = &self.inputs else {
            return Err(self.text(cx, keys::DATA_MIGRATION_PAGE_NOT_OPEN));
        };
        Ok(WebDavDraft {
            url: inputs.webdav_url.read(cx).value().to_string(),
            username: inputs.webdav_username.read(cx).value().to_string(),
            remote_directory: inputs.webdav_remote_directory.read(cx).value().to_string(),
            retention: inputs.webdav_retention.read(cx).value().to_string(),
            password: inputs.webdav_password.read(cx).value().to_string(),
            backup_password: inputs.webdav_backup_password.read(cx).value().to_string(),
            confirmation: inputs.webdav_confirm_password.read(cx).value().to_string(),
        })
    }

    fn webdav_settings_base(&self) -> tterm_core::backup::remote::WebDavBackupSettings {
        self.webdav
            .as_ref()
            .map(|status| status.settings.clone())
            .unwrap_or_default()
    }

    fn webdav_form_error(&self, error: WebDavFormError, cx: &App) -> String {
        match error {
            WebDavFormError::RetentionInvalid => {
                self.text(cx, keys::DATA_MIGRATION_REMOTE_RETENTION_INVALID)
            }
            WebDavFormError::PasswordMismatch => {
                self.text(cx, keys::DATA_MIGRATION_PASSWORD_MISMATCH)
            }
        }
    }

    fn webdav_save_form(
        &self,
        cx: &App,
    ) -> Result<
        (
            tterm_core::backup::remote::WebDavBackupSettings,
            Option<String>,
            Option<String>,
        ),
        String,
    > {
        let draft = self.webdav_draft(cx)?;
        draft
            .save(&self.webdav_settings_base())
            .map_err(|error| self.webdav_form_error(error, cx))
    }

    fn webdav_test_form(
        &self,
        cx: &App,
    ) -> Result<
        (
            tterm_core::backup::remote::WebDavBackupSettings,
            Option<String>,
        ),
        String,
    > {
        let draft = self.webdav_draft(cx)?;
        draft
            .test_connection(&self.webdav_settings_base())
            .map_err(|error| self.webdav_form_error(error, cx))
    }

    pub(crate) fn save_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let (settings, password, backup_password) = match self.webdav_save_form(cx) {
            Ok(form) => form,
            Err(error) => {
                self.set_error(error, cx);
                return;
            }
        };
        self.busy = Some(BusyAction::SaveWebDav);
        self.error = None;
        self.notice = None;
        cx.notify();
        let secrets = self.services.shared.secrets.clone();

        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::save_webdav_backup_settings(
                settings,
                password,
                backup_password,
                &secrets,
            )
            .await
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
                        Ok(status) => {
                            this.apply_webdav_status(status, window, cx);
                            this.clear_webdav_passwords(window, cx);
                            let notice = this.text(cx, keys::DATA_MIGRATION_WEBDAV_SAVED);
                            this.set_notice(notice, cx);
                            this.load_remote_backups(window, cx);
                        }
                        Err(error) => {
                            if !this.handle_verification_error(
                                &error,
                                VerificationRetry::SaveWebDav,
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

    pub(crate) fn test_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let (settings, password) = match self.webdav_test_form(cx) {
            Ok(form) => form,
            Err(error) => {
                self.set_error(error, cx);
                return;
            }
        };
        self.busy = Some(BusyAction::TestWebDav);
        self.error = None;
        self.notice = None;
        cx.notify();
        let app_version = self.app_version();
        let secrets = self.services.shared.secrets.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::test_webdav_connection(app_version, settings, password, &secrets).await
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
                            let notice = this.text(cx, keys::DATA_MIGRATION_WEBDAV_TEST_SUCCESS);
                            this.set_notice(notice, cx);
                        }
                        Err(error) => {
                            if !this.handle_vault_locked_error(
                                &error,
                                VaultRetry::TestWebDav,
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

    pub(crate) fn clear_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(BusyAction::ClearWebDav);
        self.confirmation = None;
        self.error = None;
        self.notice = None;
        cx.notify();
        let secrets = self.services.shared.secrets.clone();

        let generation = self.generation;
        let is_open = self.open;
        let task = self.run_service(async move {
            remote_service::clear_webdav_backup_settings(&secrets).await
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
                        Ok(status) => {
                            this.apply_webdav_status(status, window, cx);
                            this.remote_backups = None;
                            this.remote_selection.clear();
                            this.remote_list_error = None;
                            this.remote_vault_locked = false;
                            this.remote_row_action = None;
                            this.clear_webdav_passwords(window, cx);
                            this.notice = None;
                            cx.notify();
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                });
            });
        })
        .detach();
    }

    fn clear_webdav_passwords(&self, window: &mut Window, cx: &mut App) {
        if let Some(inputs) = &self.inputs {
            for input in [
                &inputs.webdav_password,
                &inputs.webdav_backup_password,
                &inputs.webdav_confirm_password,
            ] {
                input.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
    }
}
