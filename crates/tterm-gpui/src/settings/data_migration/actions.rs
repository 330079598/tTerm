use gpui_kit::{App, Context, Window};
use tterm_core::backup::remote::service as remote_service;
use tterm_core::backup::service as backup_service;
use tterm_core::i18n::keys;

use super::{
    BackupCategory, DataMigrationSetting, MigrationView, PendingConfirmation, SyncCategory,
};

mod automatic;
mod export;
mod import;
mod remote;
pub(super) mod sync;
mod vault;
mod verification;

use self::sync::{sync_category_checked, toggled_enabled_settings, toggled_sync_category_settings};

impl DataMigrationSetting {
    pub(crate) fn select_view(
        &mut self,
        view: MigrationView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_view == view {
            return;
        }
        self.confirmation = None;
        if view != MigrationView::Import && self.import_source.is_some() {
            self.import_source = None;
            self.import_path.clear();
            self.import_result = None;
            self.inspect_result = None;
            if let Some(inputs) = &self.inputs {
                inputs
                    .import_password
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            let task = self.run_service(remote_service::discard_webdav_download());
            cx.spawn_in(window, async move |_, _| {
                if let Err(error) = task.await {
                    eprintln!("tterm-gpui: failed to discard a WebDAV download: {error}");
                }
            })
            .detach();
        }
        self.active_view = view;
        self.notice = None;
        self.error = None;
        match view {
            MigrationView::Backup | MigrationView::History => {
                if self.automatic.is_none() || self.history.is_empty() {
                    self.load_backup_management(window, cx);
                }
            }
            MigrationView::WebDav => {
                if self.webdav.is_none() {
                    self.load_webdav_status(window, cx);
                }
                if self.sync.is_none() {
                    self.load_sync_status(window, cx);
                }
                if self.vault.status().is_none() {
                    self.load_vault_status(window, cx);
                }
            }
            MigrationView::Import => {}
        }
        cx.notify();
    }

    pub(crate) fn toggle_category(&mut self, category: BackupCategory, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let checked = !category.value(&self.selection);
        category.set(&mut self.selection, checked);
        if matches!(self.confirmation, Some(PendingConfirmation::Import)) {
            self.confirmation = None;
        }
        self.error = None;
        cx.notify();
    }

    pub(crate) fn toggle_automatic_category(
        &mut self,
        category: BackupCategory,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || category == BackupCategory::Secrets {
            return;
        }
        let Some(automatic) = self.automatic.as_mut() else {
            return;
        };
        let checked = !category.value(&automatic.selection);
        category.set(&mut automatic.selection, checked);
        automatic.selection.secrets = false;
        self.error = None;
        cx.notify();
    }

    pub(crate) fn set_automatic_frequency(
        &mut self,
        frequency: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        if let Some(automatic) = self.automatic.as_mut() {
            automatic.frequency = frequency.to_string();
            self.error = None;
            cx.notify();
        }
    }

    pub(crate) fn toggle_sync_category(
        &mut self,
        category: SyncCategory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(sync) = &self.sync else {
            return;
        };
        let next = toggled_sync_category_settings(&sync.settings, category);
        self.save_sync(next, false, window, cx);
    }

    pub(crate) fn sync_category_value(&self, category: SyncCategory) -> bool {
        self.sync
            .as_ref()
            .is_some_and(|sync| sync_category_checked(&sync.settings, category))
    }

    pub(crate) fn toggle_sync_enabled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(sync) = &self.sync else {
            return;
        };
        let (next, sync_after_save) = toggled_enabled_settings(&sync.settings);
        self.save_sync(next, sync_after_save, window, cx);
    }

    pub(crate) fn request_confirmation(
        &mut self,
        confirmation: PendingConfirmation,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.confirmation = Some(confirmation);
        self.notice = None;
        self.error = None;
        cx.notify();
    }

    pub(crate) fn cancel_confirmation(&mut self, cx: &mut Context<Self>) {
        self.confirmation = None;
        cx.notify();
    }

    pub(crate) fn confirm_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A confirmation stays pending while the page is busy, because every
        // action refuses to start then and consuming it would silently drop
        // the user's choice.
        if self.busy.is_some() {
            return;
        }
        let Some(confirmation) = self.confirmation.take() else {
            return;
        };
        match confirmation {
            PendingConfirmation::Import => self.import_backup(window, cx),
            PendingConfirmation::DeleteHistory { path, .. } => {
                self.delete_history(path, window, cx)
            }
            PendingConfirmation::ClearWebDav => self.clear_webdav(window, cx),
            PendingConfirmation::DeleteRemote { file_name } => {
                self.delete_remote_backup_or_unlock(file_name, window, cx)
            }
            PendingConfirmation::DeleteRemoteSelected { file_names } => {
                self.delete_remote_backups_or_unlock(file_names, window, cx)
            }
            PendingConfirmation::ResetSync => self.reset_sync(window, cx),
        }
    }

    pub(crate) fn load_backup_management(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let is_open = self.open;

        let task = self.run_service(async move {
            let automatic = backup_service::get_automatic_backup_settings().await;
            let history = backup_service::list_backup_history().await;
            Ok((automatic, history))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (automatic, history) = task
                .await
                .unwrap_or_else(|error| (Err(error.clone()), Err(error)));

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    match automatic {
                        Ok(settings) => this.apply_automatic_settings(settings, window, cx),
                        Err(error) => this.set_error(error, cx),
                    }
                    match history {
                        Ok(history) => this.history = history,
                        Err(error) => this.set_error(error, cx),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn apply_automatic_settings(
        &mut self,
        settings: tterm_core::backup::AutomaticBackupSettings,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(inputs) = &self.inputs {
            inputs.automatic_retention.update(cx, |input, cx| {
                input.set_value(settings.retention_count.to_string(), window, cx);
            });
        }
        self.automatic = Some(settings);
    }

    pub(crate) fn load_webdav_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let is_open = self.open;
        let services = self.services.clone();
        let task = self.run_service(async move {
            remote_service::get_webdav_backup_status(&services.shared.secrets).await
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let should_list = result
                .as_ref()
                .is_ok_and(|status| !status.settings.url.trim().is_empty() && status.has_password);
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    match result {
                        Ok(status) => {
                            this.apply_webdav_status(status, window, cx);
                            if should_list {
                                this.load_remote_backups(window, cx);
                            }
                        }
                        Err(error) => {
                            // A locked vault is shown as a banner, not as a
                            // failure to read the server settings.
                            if !this.observe_vault_locked_error(
                                &error,
                                Some(
                                    crate::settings::data_migration::vault::VaultRetry::ListRemoteBackups,
                                ),
                                cx,
                            ) {
                                this.set_error(error, cx);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(crate) fn load_sync_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        let is_open = self.open;

        let task =
            self.run_service(async move { tterm_core::sync::service::get_sync_status().await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    match result {
                        Ok(status) => this.sync = Some(status),
                        Err(error) => this.set_error(error, cx),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    fn apply_webdav_status(
        &mut self,
        status: tterm_core::backup::remote::WebDavBackupStatus,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(inputs) = &self.inputs {
            let settings = &status.settings;
            inputs.webdav_url.update(cx, |input, cx| {
                input.set_value(settings.url.clone(), window, cx);
            });
            inputs.webdav_username.update(cx, |input, cx| {
                input.set_value(settings.username.clone(), window, cx);
            });
            inputs.webdav_remote_directory.update(cx, |input, cx| {
                input.set_value(settings.remote_directory.clone(), window, cx);
            });
            inputs.webdav_retention.update(cx, |input, cx| {
                input.set_value(settings.retention_count.to_string(), window, cx);
            });
            let saved = self.text(cx, keys::DATA_MIGRATION_WEBDAV_PASSWORD_SAVED);
            let password_placeholder = if status.has_password {
                saved.clone()
            } else {
                String::new()
            };
            let backup_placeholder = if status.has_backup_password {
                saved
            } else {
                String::new()
            };
            inputs.webdav_password.update(cx, |input, cx| {
                input.set_placeholder(password_placeholder, window, cx);
            });
            inputs.webdav_backup_password.update(cx, |input, cx| {
                input.set_placeholder(backup_placeholder, window, cx);
            });
        }
        self.webdav = Some(status);
    }
}
