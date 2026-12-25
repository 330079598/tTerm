//! Reading the vault status and unlocking saved passwords explicitly.
//!
//! Passive work only reads the status: opening the page or entering the WebDAV
//! tab must never ask for a master password or rerun an action. Only a user
//! action opens the prompt, and only a successful explicit unlock reruns the
//! operation whose retry was recorded, exactly once.

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;
#[cfg(test)]
use tterm_core::ssh::secret_store::types::SecretBackendStatus;

use crate::settings::data_migration::vault::{self, VAULT_LOCKED, VaultRetry};

use super::DataMigrationSetting;

impl DataMigrationSetting {
    /// Reads the vault status without opening the prompt or running a retry.
    pub(crate) fn load_vault_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(status) = self.vault_status_for_test.clone() {
            self.vault.apply_status(status);
            cx.notify();
            return;
        }
        let generation = self.generation;
        let is_open = self.open;
        let secrets = self.services.shared.secrets.clone();
        let task = self.run_service(async move { vault::load_vault_status(secrets).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    match result {
                        Ok(status) => {
                            // Loading a status is passive. A retry kept from
                            // another action is released here without running,
                            // and the prompt stays closed.
                            this.vault.apply_status(status);
                        }
                        Err(error) => this.set_error(error, cx),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Notes a locked error from passive work and keeps its retry target.
    ///
    /// The banner shows the locked state, but the prompt stays closed: the user
    /// has to ask for it. Returns whether `error` was a locked error.
    pub(crate) fn observe_vault_locked_error(
        &mut self,
        error: &str,
        retry: Option<VaultRetry>,
        cx: &mut Context<Self>,
    ) -> bool {
        let locked = self.vault.observe_locked_error(error, retry);
        if locked {
            cx.notify();
        }
        locked
    }

    /// Handles a locked error from a user-initiated operation.
    ///
    /// The prompt opens only when the loaded status says this device can
    /// unlock; otherwise the card keeps the Settings > Security hint.
    pub(crate) fn handle_vault_locked_error(
        &mut self,
        error: &str,
        retry: VaultRetry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !vault::is_vault_locked_error(error) {
            return false;
        }
        // Keep the action even when the prompt cannot open right now, so the
        // banner can offer Settings > Security instead of silently dropping
        // the operation the user just ran.
        self.vault.observe_locked_error(error, Some(retry.clone()));
        self.request_unlock(Some(retry), window, cx);
        true
    }

    /// Opens the unlock prompt for an explicit user action.
    pub(crate) fn request_unlock(
        &mut self,
        retry: Option<VaultRetry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() || !self.vault.start_unlock(retry) {
            return;
        }
        if let Some(inputs) = &self.inputs {
            inputs.vault_password.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            });
        }
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    /// Unlocks the vault with the master password typed in the prompt.
    pub(crate) fn submit_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = &self.inputs else {
            return;
        };
        let password = inputs.vault_password.read(cx).value().to_string();
        if password.is_empty() {
            return;
        }
        let Some(attempt) = self.vault.submit_unlock() else {
            return;
        };
        // The typed password goes to the core and never stays in the field.
        inputs
            .vault_password
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.error = None;
        self.notice = None;
        cx.notify();
        let secrets = self.services.shared.secrets.clone();
        let data_dir = self.services.shared.paths.data_dir.clone();
        let generation = self.generation;
        let is_open = self.open;
        let task =
            self.run_service(async move { vault::unlock_vault(secrets, data_dir, password).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;

            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !is_open || !this.open || this.generation != generation {
                        return;
                    }
                    let retry = this.vault.finish_unlock(attempt, result);
                    if this.vault.prompt_visible() {
                        // A wrong password keeps the prompt open and its error
                        // in the banner so the user can correct it.
                        if let Some(inputs) = &this.inputs {
                            inputs
                                .vault_password
                                .update(cx, |input, cx| input.focus(window, cx));
                        }
                    } else if this.vault.is_unlocked() {
                        let notice = this.text(cx, keys::SECRET_STORAGE_UNLOCKED);
                        this.set_notice(notice, cx);
                        this.run_vault_retry(retry, window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Closes the prompt and forgets the operation that needed it.
    pub(crate) fn cancel_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(inputs) = &self.inputs {
            inputs
                .vault_password
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.vault.cancel_unlock();
        self.error = None;
        self.notice = None;
        cx.notify();
    }

    /// Makes every later status read report `status` instead of probing the
    /// machine's credential store. Tests install it before the page opens.
    #[cfg(test)]
    pub(crate) fn set_vault_status_for_test(&mut self, status: SecretBackendStatus) {
        self.vault_status_for_test = Some(status);
    }

    /// Runs the operation an explicit unlock was waiting for, once.
    fn run_vault_retry(
        &mut self,
        retry: Option<VaultRetry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match retry {
            Some(VaultRetry::ListRemoteBackups) => self.load_remote_backups(window, cx),
            Some(VaultRetry::TestWebDav) => self.test_webdav(window, cx),
            Some(VaultRetry::UploadWebDav) => self.upload_webdav(window, cx),
            Some(VaultRetry::RestoreRemoteBackup { file_name }) => {
                self.restore_remote_backup(file_name, window, cx)
            }
            Some(VaultRetry::SaveRemoteBackup {
                file_name,
                output_path,
            }) => self.save_remote_download(file_name, output_path, window, cx),
            Some(VaultRetry::DeleteRemoteBackups { file_names }) => {
                self.delete_remote_backups(file_names, window, cx)
            }
            Some(VaultRetry::Sync) => self.sync_now(window, cx),
            None => {}
        }
    }

    /// Downloads a remote backup, asking for the destination before unlocking.
    ///
    /// The chosen path is kept in the retry, so a successful unlock saves the
    /// backup without reopening the picker.
    pub(crate) fn choose_remote_download_or_unlock(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        if !self.vault.is_locked() {
            self.choose_remote_download(file_name, window, cx);
            return;
        }
        // There is nothing this page can do while the status cannot unlock.
        if !self.vault.can_unlock() {
            return;
        }
        let receiver = cx.prompt_for_new_path(&self.downloads_directory(), Some(&file_name));
        let generation = self.generation;
        let is_open = self.open;
        cx.spawn_in(window, async move |this, cx| {
            let selected = match receiver.await {
                Ok(Ok(Some(path))) => Some(path),
                _ => None,
            };
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |app, cx| {
                    if !is_open || !app.open || app.generation != generation {
                        return;
                    }
                    let Some(path) = selected else {
                        return;
                    };
                    // Unlocked while the picker was open: the download can
                    // start straight away.
                    if !app.vault.is_locked() {
                        app.save_remote_download(file_name.clone(), path, window, cx);
                        return;
                    }
                    app.handle_vault_locked_error(
                        VAULT_LOCKED,
                        VaultRetry::SaveRemoteBackup {
                            file_name: file_name.clone(),
                            output_path: path,
                        },
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    /// Restores a remote backup, or unlocks the vault that holds its password.
    pub(crate) fn restore_remote_backup_or_unlock(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault.is_locked() {
            self.handle_vault_locked_error(
                VAULT_LOCKED,
                VaultRetry::RestoreRemoteBackup { file_name },
                window,
                cx,
            );
            return;
        }
        self.restore_remote_backup(file_name, window, cx);
    }

    /// Deletes one remote backup, or unlocks the vault first.
    pub(crate) fn delete_remote_backup_or_unlock(
        &mut self,
        file_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault.is_locked() {
            self.handle_vault_locked_error(
                VAULT_LOCKED,
                VaultRetry::DeleteRemoteBackups {
                    file_names: vec![file_name],
                },
                window,
                cx,
            );
            return;
        }
        self.delete_remote_backup(file_name, window, cx);
    }

    /// Deletes remote backups, or unlocks the vault first.
    pub(crate) fn delete_remote_backups_or_unlock(
        &mut self,
        file_names: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.vault.is_locked() {
            self.handle_vault_locked_error(
                VAULT_LOCKED,
                VaultRetry::DeleteRemoteBackups { file_names },
                window,
                cx,
            );
            return;
        }
        self.delete_remote_backups(file_names, window, cx);
    }

    /// Synchronizes the categories, or unlocks the vault that holds them.
    pub(crate) fn sync_now_or_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.vault.is_locked() {
            self.handle_vault_locked_error(VAULT_LOCKED, VaultRetry::Sync, window, cx);
            return;
        }
        self.sync_now(window, cx);
    }
}
