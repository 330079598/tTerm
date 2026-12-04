//! The security settings' asynchronous work: loading, changing the vault,
//! revealing and deleting saved passwords, the key vault and known hosts.
//!
//! Every core call runs on the shared runtime. A result is applied only while
//! the page is still open and belongs to its latest generation, so reopening
//! the page never shows a list an older visit loaded.

use std::fmt::Display;

use gpui_kit::Context;
use tterm_core::ssh::key_vault::VaultKeySummary;
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;
use tterm_core::ssh::secret_store::types::SecretBackendStatus;
use tterm_core::ssh::secret_store::verification::{VERIFICATION_REQUIRED, VerificationPurpose};
use tterm_platform::verification::CANCELED;

use super::SecuritySetting;
use super::actions;
use super::state::{SecurityConfirmKind, UnlockPurpose, VaultAction, VerificationPromptState};
use super::validation::{PasswordValidationError, passwords_match};

mod keys;
mod known_hosts;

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

    /// Starts one write, refusing it while another is running.
    fn begin(&mut self, action: VaultAction) -> bool {
        if self.state.submitting() {
            return false;
        }
        self.state.busy_action = Some(action);
        self.state.error = None;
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
                match snapshot.vault_keys {
                    Ok(keys) => {
                        this.state.vault_keys = keys;
                        this.state.vault_keys_error = None;
                    }
                    Err(error) => this.state.vault_keys_error = Some(error),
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
        cx.notify();
    }

    pub fn cancel_password_mode(&mut self, cx: &mut Context<Self>) {
        self.state.choosing_password_mode = false;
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
        if !self.begin(VaultAction::ModeChange) {
            return;
        }
        let handle = self.runtime().spawn(actions::set_storage_mode(
            self.secrets(),
            mode.to_string(),
            password,
        ));
        self.await_status(cx, handle, |this, cx| {
            this.state.choosing_password_mode = false;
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
        if !self.begin(VaultAction::Unlock) {
            return;
        }
        let handle = self.runtime().spawn(actions::unlock_vault(
            self.secrets(),
            self.data_dir(),
            password,
        ));
        self.await_status(cx, handle, |this, cx| {
            this.state.clear_sensitive_fields();
            this.reload(cx);
        });
    }

    pub fn lock(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::Lock) {
            return;
        }
        self.state.clear_sensitive_fields();
        let handle = self.runtime().spawn(actions::lock_vault(self.secrets()));
        self.await_status(cx, handle, |this, _cx| {
            this.state.vault_keys.clear();
            this.state.vault_keys_error = None;
        });
    }

    pub fn retry_system_unlock(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RetrySystemUnlock) {
            return;
        }
        let handle = self
            .runtime()
            .spawn(actions::retry_system_unlock(self.secrets()));
        self.await_status(cx, handle, |this, cx| this.reload(cx));
    }

    pub fn reset_saved_passwords(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::ResetSavedPasswords) {
            return;
        }
        self.state.clear_sensitive_fields();
        let handle = self
            .runtime()
            .spawn(actions::reset_saved_passwords(self.secrets()));
        self.await_status(cx, handle, |this, cx| this.reload(cx));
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
        let handle = self.runtime().spawn(actions::change_vault_password(
            self.secrets(),
            current.to_string(),
            new.to_string(),
        ));
        self.await_status(cx, handle, |this, cx| this.reload(cx));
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
        let handle = self.runtime().spawn(actions::set_master_password(
            self.secrets(),
            new.to_string(),
        ));
        self.await_status(cx, handle, |this, _cx| {
            this.state.error = None;
        });
    }

    /// Removes the recovery password after the confirmation dialog.
    pub fn remove_master_password(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RemoveRecovery) {
            return;
        }
        let handle = self
            .runtime()
            .spawn(actions::remove_master_password(self.secrets()));
        self.await_status(cx, handle, |this, cx| this.reload(cx));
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
                    }
                    Err(error) => this.state.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows or hides one saved password. Asking again while it is shown
    /// hides it without another verification.
    pub fn toggle_reveal(&mut self, entry: SavedSecretEntry, cx: &mut Context<Self>) {
        if self.state.revealed_secret_key.as_deref() == Some(entry.key.as_str()) {
            self.hide_revealed_secret(cx);
            return;
        }
        self.reveal_key(entry.key, cx);
    }

    fn reveal_key(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RevealSecret) {
            return;
        }
        self.state.revealed_secret_key = None;
        self.state.revealed_password = None;
        self.state.reveal_error = None;
        let shown = key.clone();
        let handle = self
            .runtime()
            .spawn(actions::reveal_saved_secret(self.secrets(), key));
        self.spawn(cx, handle, move |this, result, _cx| {
            this.state.busy_action = None;
            match result {
                Ok(password) => {
                    this.state.revealed_secret_key = Some(shown);
                    this.state.revealed_password = Some(password);
                    this.state.reveal_error = None;
                }
                Err(error) if error.starts_with(VERIFICATION_REQUIRED) => {
                    this.state.verification = Some(VerificationPromptState {
                        purpose: VerificationPurpose::Reveal,
                        pending_secret_key: Some(shown),
                        password: String::new(),
                        error: None,
                        submitting: false,
                    });
                }
                Err(error) => this.state.reveal_error = Some(error),
            }
        });
    }

    pub fn hide_revealed_secret(&mut self, cx: &mut Context<Self>) {
        self.state.revealed_secret_key = None;
        self.state.revealed_password = None;
        self.state.reveal_error = None;
        cx.notify();
    }

    /// Confirms the person at the keyboard and retries the reveal that asked.
    pub fn submit_verification(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.state.verification.clone() else {
            return;
        };
        if prompt.submitting {
            return;
        }
        let password = Some(prompt.password.clone()).filter(|password| !password.is_empty());
        if password.is_none() && self.state.status.verification_method == "masterPassword" {
            self.set_verification_error(PasswordValidationError::PasswordRequired);
            return;
        }
        if let Some(prompt) = self.state.verification.as_mut() {
            prompt.submitting = true;
            prompt.error = None;
        }
        let verifier = self.services.shared.platform.verification.clone();
        let purpose = prompt.purpose;
        let pending = prompt.pending_secret_key;
        let handle = self.runtime().spawn(actions::verify_user(
            self.secrets(),
            verifier,
            purpose,
            password,
        ));
        self.spawn(cx, handle, move |this, result, cx| {
            if let Some(prompt) = this.state.verification.as_mut() {
                prompt.submitting = false;
            }
            match result {
                Ok(()) => {
                    this.state.verification = None;
                    if let Some(key) = pending {
                        this.reveal_key(key, cx);
                    }
                }
                Err(error) if error == CANCELED => {
                    this.state.verification = None;
                }
                Err(error) => {
                    if let Some(prompt) = this.state.verification.as_mut() {
                        prompt.error = Some(error);
                    }
                }
            }
        });
    }

    fn set_verification_error(&mut self, error: PasswordValidationError) {
        if let Some(prompt) = self.state.verification.as_mut() {
            prompt.error = Some(error.message().to_string());
            prompt.submitting = false;
        }
    }

    pub fn cancel_verification(&mut self, cx: &mut Context<Self>) {
        self.state.verification = None;
        cx.notify();
    }

    /// Asks for confirmation before deleting a saved password.
    pub fn request_delete_secret(&mut self, entry: SavedSecretEntry, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::DeleteSavedSecret {
            key: entry.key,
            label: entry.label,
        });
        cx.notify();
    }

    fn delete_secret(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::DeleteSecret) {
            return;
        }
        let deleting = key.clone();
        let handle = self
            .runtime()
            .spawn(actions::delete_saved_secret(self.secrets(), key));
        self.spawn(cx, handle, move |this, result, _cx| {
            this.state.busy_action = None;
            match result {
                Ok(_) => {
                    this.state
                        .saved_secrets
                        .retain(|entry| entry.key != deleting);
                    if this.state.revealed_secret_key.as_deref() == Some(deleting.as_str()) {
                        this.state.revealed_secret_key = None;
                        this.state.revealed_password = None;
                    }
                    this.state.error = None;
                }
                Err(error) => this.state.error = Some(error),
            }
        });
    }

    /// Runs the destructive change the confirmation dialog names.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.state.confirm.take() else {
            return;
        };
        match confirm {
            SecurityConfirmKind::SwitchToMemory => {
                self.set_storage_mode("memory", None, cx);
            }
            SecurityConfirmKind::SwitchToSystem => {
                self.set_storage_mode("system", None, cx);
            }
            SecurityConfirmKind::ResetSavedPasswords => self.reset_saved_passwords(cx),
            SecurityConfirmKind::RemoveRecoveryPassword => self.remove_master_password(cx),
            SecurityConfirmKind::DeleteSavedSecret { key, .. } => self.delete_secret(key, cx),
            SecurityConfirmKind::DeleteVaultKey { id, .. } => self.delete_key(id, cx),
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

    /// Asks for confirmation before switching to a mode that stops saving
    /// passwords, or that relies on the credential store.
    pub fn request_storage_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        let confirm = match mode {
            "memory" if self.state.storage_mode() != "memory" => {
                Some(SecurityConfirmKind::SwitchToMemory)
            }
            "system" if self.state.storage_mode() != "system" => {
                Some(SecurityConfirmKind::SwitchToSystem)
            }
            _ => None,
        };
        match confirm {
            Some(confirm) => {
                self.state.confirm = Some(confirm);
                cx.notify();
            }
            None => self.set_storage_mode(mode, None, cx),
        }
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
