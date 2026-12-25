//! The security settings' asynchronous work: loading, changing the vault,
//! revealing and deleting saved passwords, the key vault and known hosts.
//!
//! Every core call runs on the shared runtime. A result is applied only while
//! the page is still open and belongs to its latest generation, so reopening
//! the page never shows a list an older visit loaded.

use std::fmt::Display;

use gpui_kit::Context;
use tterm_core::i18n::keys::security;
use tterm_core::ssh::key_vault::VaultKeySummary;
use tterm_core::ssh::secret_store::types::SecretBackendStatus;

use super::SecuritySetting;
use super::actions;
use super::state::{SecurityConfirmKind, UnlockPurpose, VaultAction};
use super::validation::passwords_match;
use super::vault_cards::mode_description_key;

mod keys;
mod known_hosts;
mod saved_secrets;
mod verification;

/// A task that never reported a result, so the page still shows an error.
fn task_stopped(error: impl Display) -> String {
    format!("The security settings task stopped before it reported a result: {error}")
}

/// Keeps the vault list ordered by name, replacing a key that was updated.
fn upsert_key(keys: &mut Vec<VaultKeySummary>, key: VaultKeySummary) {
    match keys.iter_mut().find(|existing| existing.id == key.id) {
        Some(existing) => *existing = key,
        None => keys.push(key),
    }
    keys.sort_by_key(|key| key.name.to_lowercase());
}

impl SecuritySetting {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.services.shared.runtime.clone()
    }

    fn secrets(&self) -> tterm_core::ssh::secret_store::types::SecretStoreState {
        self.services.shared.secrets.clone()
    }

    fn data_dir(&self) -> std::path::PathBuf {
        self.services.shared.paths.data_dir.clone()
    }

    /// Drops the key list and its selection when passwords are not saved, so
    /// a previous list cannot survive a switch to memory mode.
    fn clear_vault_keys_for_memory(&mut self) {
        self.state.vault_keys.clear();
        self.state.selected_vault_key_ids.clear();
        self.state.vault_keys_error = None;
    }

    /// Starts one write, refusing it while another is running.
    fn begin(&mut self, action: VaultAction) -> bool {
        if self.state.submitting() {
            return false;
        }
        self.state.busy_action = Some(action);
        self.state.error = None;
        self.state.notice = None;
        true
    }

    /// Applies `handle`'s result while the page is still the one that asked.
    fn spawn<T, F>(
        &self,
        cx: &mut Context<Self>,
        handle: tokio::task::JoinHandle<Result<T, String>>,
        apply: F,
    ) where
        T: Send + 'static,
        F: FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
    {
        let generation = self.generation;
        let open = self.open;
        cx.spawn(async move |this, cx| {
            let result = handle
                .await
                .unwrap_or_else(|error| Err(task_stopped(error)));
            let _ = this.update(cx, |this, cx| {
                if !open || !this.open || this.generation != generation {
                    return;
                }
                apply(this, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Applies a status result, then runs `after` on success.
    fn await_status<F>(
        &mut self,
        cx: &mut Context<Self>,
        handle: tokio::task::JoinHandle<Result<SecretBackendStatus, String>>,
        after: F,
    ) where
        F: FnOnce(&mut Self, &mut Context<Self>) + 'static,
    {
        self.spawn(cx, handle, move |this, result, cx| {
            this.state.busy_action = None;
            match result {
                Ok(status) => {
                    this.state.status = status;
                    this.state.status_loaded = true;
                    this.state.error = None;
                    after(this, cx);
                }
                Err(error) => this.state.error = Some(error),
            }
        });
    }

    /// Reads the status and every list the page shows.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let handle = self
            .runtime()
            .spawn(actions::load_security_snapshot(self.secrets()));
        self.spawn(cx, handle, |this, result, _cx| match result {
            Ok(snapshot) => {
                this.state.status = snapshot.status;
                this.state.status_loaded = true;
                this.state.saved_secrets = snapshot.saved_secrets;
                this.state.prune_saved_secret_selection();
                match snapshot.vault_keys {
                    Ok(keys) => {
                        this.state.vault_keys = keys;
                        this.state.prune_vault_key_selection();
                        this.state.vault_keys_error = None;
                    }
                    Err(error) => {
                        if this.state.storage_mode() == "memory" {
                            this.clear_vault_keys_for_memory();
                        } else {
                            this.state.vault_keys_error = Some(error);
                        }
                    }
                }
                match snapshot.known_hosts {
                    Ok(entries) => {
                        this.state.known_hosts = entries;
                        this.state.known_hosts_error = None;
                        this.state.prune_known_host_selection();
                    }
                    Err(error) => this.state.known_hosts_error = Some(error),
                }
                this.state.error = None;
            }
            Err(error) => this.state.error = Some(error),
        });
    }

    /// Reads the status and lists again after a change that unlocks them.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    /// Shows the first master password form instead of switching at once.
    pub fn choose_password_mode(&mut self, cx: &mut Context<Self>) {
        self.state.choosing_password_mode = true;
        self.state.error = None;
        self.clear_password_inputs_pending = true;
        cx.notify();
    }

    pub fn cancel_password_mode(&mut self, cx: &mut Context<Self>) {
        self.state.choosing_password_mode = false;
        self.clear_password_inputs_pending = true;
        cx.notify();
    }

    /// Switches the storage mode, or shows the first master password form when
    /// password mode needs one and none was typed.
    pub fn set_storage_mode(
        &mut self,
        mode: &str,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let password = password.filter(|password| !password.is_empty());
        if mode == "password" && !self.state.status.has_master_password && password.is_none() {
            self.choose_password_mode(cx);
            return;
        }
        self.state.choosing_password_mode = false;
        if !self.begin(VaultAction::ModeChange) {
            return;
        }
        self.clear_password_inputs_pending = true;
        let handle = self.runtime().spawn(actions::set_storage_mode(
            self.secrets(),
            mode.to_string(),
            password,
        ));
        let description_key = mode_description_key(mode);
        self.await_status(cx, handle, move |this, cx| {
            if this.state.storage_mode() == "memory" {
                this.clear_vault_keys_for_memory();
            }
            let description = this.text(cx, description_key);
            this.show_notice(security::MODE_SAVED, Some(description), cx);
            this.reload(cx);
        });
    }

    /// Unlocks saved passwords, sets the first one, migrates or recovers.
    pub fn unlock(&mut self, password: String, cx: &mut Context<Self>) {
        if let Err(error) = super::validation::validate_unlock_password(&password) {
            self.state.error = Some(error.message().to_string());
            cx.notify();
            return;
        }
        let was_pending = self.state.status.migration_pending;
        let setting_first = self.state.unlock_purpose() == Some(UnlockPurpose::SetPassword);
        if !self.begin(VaultAction::Unlock) {
            return;
        }
        let handle = self.runtime().spawn(actions::unlock_vault(
            self.secrets(),
            self.data_dir(),
            password,
        ));
        self.await_status(cx, handle, move |this, cx| {
            this.state.clear_sensitive_fields();
            this.clear_password_inputs_pending = true;
            let (title, description) = match (was_pending, setting_first) {
                (true, _) => (security::MIGRATED, Some(security::MIGRATED_DESCRIPTION)),
                (false, true) => (
                    security::PASSWORD_SET,
                    Some(security::PASSWORD_SET_DESCRIPTION),
                ),
                (false, false) => (security::UNLOCKED, Some(security::UNLOCKED_DESCRIPTION)),
            };
            let description = description.map(|key| this.text(cx, key));
            this.show_notice(title, description, cx);
            this.reload(cx);
        });
    }

    pub fn lock(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::Lock) {
            return;
        }
        self.reveal_generation = self.reveal_generation.wrapping_add(1);
        self.state.clear_sensitive_fields();
        let handle = self.runtime().spawn(actions::lock_vault(self.secrets()));
        self.await_status(cx, handle, |this, cx| {
            this.state.vault_keys.clear();
            this.state.selected_vault_key_ids.clear();
            this.state.vault_keys_error = None;
            let description = this.text(cx, security::LOCKED_DESCRIPTION);
            this.show_notice(security::LOCKED, Some(description), cx);
        });
    }

    pub fn retry_system_unlock(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RetrySystemUnlock) {
            return;
        }
        let handle = self
            .runtime()
            .spawn(actions::retry_system_unlock(self.secrets()));
        self.await_status(cx, handle, |this, cx| {
            let description = this.text(cx, security::UNLOCKED_DESCRIPTION);
            this.show_notice(security::UNLOCKED, Some(description), cx);
            this.reload(cx);
        });
    }

    pub fn reset_saved_passwords(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::ResetSavedPasswords) {
            return;
        }
        self.reveal_generation = self.reveal_generation.wrapping_add(1);
        self.state.clear_sensitive_fields();
        let handle = self
            .runtime()
            .spawn(actions::reset_saved_passwords(self.secrets()));
        self.await_status(cx, handle, |this, cx| {
            let description = this.text(cx, security::RESET_DONE_DESCRIPTION);
            this.show_notice(security::RESET_DONE, Some(description), cx);
            this.reload(cx);
        });
    }

    /// Changes the master password after checking both new fields.
    pub fn change_password(
        &mut self,
        current: &str,
        new: &str,
        confirm: &str,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = super::validation::validate_password_change(current, new, confirm) {
            self.state.error = Some(error.message().to_string());
            cx.notify();
            return;
        }
        if !self.begin(VaultAction::ChangePassword) {
            return;
        }
        self.clear_password_inputs_pending = true;
        let handle = self.runtime().spawn(actions::change_vault_password(
            self.secrets(),
            current.to_string(),
            new.to_string(),
        ));
        self.await_status(cx, handle, |this, cx| {
            let description = this.text(cx, security::PASSWORD_CHANGED_DESCRIPTION);
            this.show_notice(security::PASSWORD_CHANGED, Some(description), cx);
            this.reload(cx);
        });
    }

    /// Sets a first master password or a recovery password.
    pub fn set_master_password(&mut self, new: &str, confirm: &str, cx: &mut Context<Self>) {
        if let Err(error) = super::validation::validate_new_password(new, confirm) {
            self.state.error = Some(error.message().to_string());
            cx.notify();
            return;
        }
        if !self.begin(VaultAction::SetRecovery) {
            return;
        }
        self.clear_password_inputs_pending = true;
        let handle = self.runtime().spawn(actions::set_master_password(
            self.secrets(),
            new.to_string(),
        ));
        self.await_status(cx, handle, |this, cx| {
            let description = this.text(cx, security::RECOVERY_SAVED_DESCRIPTION);
            this.show_notice(security::RECOVERY_SAVED, Some(description), cx);
        });
    }

    /// Removes the recovery password after the confirmation dialog.
    pub fn remove_master_password(&mut self, cx: &mut Context<Self>) {
        self.remove_recovery_password(cx);
    }

    /// Saves the startup prompt through the live config state.
    pub fn toggle_prompt_unlock_on_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::StartupPrompt) {
            return;
        }
        let task = actions::save_prompt_unlock_on_startup(&self.config, enabled, cx);
        let generation = self.generation;
        let open = self.open;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if !open || !this.open || this.generation != generation {
                    return;
                }
                this.state.busy_action = None;
                match result {
                    Ok(()) => {
                        this.state.prompt_unlock_on_startup =
                            this.config.read(cx).prompt_unlock_vault_on_startup();
                        this.state.error = None;
                        let description = this.text(
                            cx,
                            if enabled {
                                security::STARTUP_PROMPT_ENABLED_DESCRIPTION
                            } else {
                                security::STARTUP_PROMPT_DISABLED_DESCRIPTION
                            },
                        );
                        this.show_notice(security::STARTUP_PROMPT_SAVED, Some(description), cx);
                    }
                    Err(error) => this.state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Runs the destructive change the confirmation dialog names.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.state.confirm.take() else {
            return;
        };
        cx.notify();
        match confirm {
            SecurityConfirmKind::ResetSavedPasswords => self.reset_saved_passwords(cx),
            SecurityConfirmKind::RemoveRecoveryPassword => self.remove_master_password(cx),
            SecurityConfirmKind::DeleteSavedSecret { key, .. } => self.delete_secret(key, cx),
            SecurityConfirmKind::DeleteSavedSecrets { keys } => {
                self.delete_secrets(keys, cx);
            }
            SecurityConfirmKind::DeleteVaultKey { id, name, .. } => self.delete_key(id, name, cx),
            SecurityConfirmKind::DeleteVaultKeys { ids, .. } => self.delete_keys(ids, cx),
            SecurityConfirmKind::DeleteKnownHosts { ids, .. } => {
                self.delete_known_hosts(ids, cx);
            }
        }
    }

    /// Dismisses the confirmation dialog without changing anything.
    pub fn dismiss_confirm(&mut self, cx: &mut Context<Self>) {
        self.state.confirm = None;
        cx.notify();
    }

    /// Switches the storage mode at once, as the reference settings tab does:
    /// only the first master password of password mode needs a form.
    pub fn request_storage_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.set_storage_mode(mode, None, cx);
    }

    /// Asks for confirmation before deleting every saved password that can
    /// no longer be decrypted.
    pub fn request_reset_saved_passwords(&mut self, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::ResetSavedPasswords);
        cx.notify();
    }

    /// Asks for confirmation before removing the recovery password.
    pub fn request_remove_recovery(&mut self, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::RemoveRecoveryPassword);
        cx.notify();
    }

    /// The purpose the password box is serving, if it is shown at all.
    pub fn unlock_purpose(&self) -> Option<UnlockPurpose> {
        self.state.unlock_purpose()
    }

    /// Whether two typed new passwords can be saved.
    pub fn passwords_match(&self, new: &str, confirm: &str) -> bool {
        passwords_match(new, confirm)
    }
}
