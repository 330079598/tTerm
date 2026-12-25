//! The verification prompt, and the retry of the operation that was refused
//! until the person at the keyboard proved who they are.
//!
//! The core answers a refused operation with `VERIFICATION_REQUIRED` and the
//! method it wants. Automatic mode with Touch ID or Windows Hello runs the OS
//! check at once, so no password dialog ever opens for it; a master password
//! opens the prompt and retries the operation after it is submitted.

use gpui_kit::Context;
use tterm_core::i18n::keys;
use tterm_core::ssh::secret_store::verification::{VERIFICATION_REQUIRED, VerificationPurpose};
use tterm_platform::verification::CANCELED;

use super::super::SecuritySetting;
use super::super::actions;
use super::super::state::{PendingVerifiedAction, VaultAction, VerificationPromptState};
use super::super::validation::PasswordValidationError;

impl SecuritySetting {
    /// Starts the check the core asked for.
    ///
    /// Returns whether `error` was a verification request; an ordinary error
    /// keeps its own report on the operation that produced it.
    pub(crate) fn handle_verification_required(
        &mut self,
        error: &str,
        action: PendingVerifiedAction,
        cx: &mut Context<Self>,
    ) -> bool {
        if !error.starts_with(VERIFICATION_REQUIRED) {
            return false;
        }
        let purpose = action.purpose();
        if self.state.status.verification_method == "system" {
            self.verify_and_retry(purpose, None, action, cx);
        } else {
            self.clear_password_inputs_pending = true;
            self.clear_pending_error(&action);
            self.state.verification = Some(VerificationPromptState {
                purpose,
                pending_action: action,
                password: String::new(),
                error: None,
                submitting: false,
            });
            cx.notify();
        }
        true
    }

    /// Checks the typed master password, then runs the pending operation.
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
        self.verify_user(prompt.purpose, password, Some(prompt.pending_action), cx);
    }

    /// Abandons the prompt without running the operation that asked.
    pub fn cancel_verification(&mut self, cx: &mut Context<Self>) {
        self.state.verification = None;
        self.clear_password_inputs_pending = true;
        cx.notify();
    }

    /// Clears the line the pending operation reports its own failures on, so
    /// an old message does not sit beside the new prompt.
    fn clear_pending_error(&mut self, action: &PendingVerifiedAction) {
        match action {
            PendingVerifiedAction::RevealSecret(_) => self.state.reveal_error = None,
            PendingVerifiedAction::ExportVaultKey { .. } => self.state.vault_keys_error = None,
            PendingVerifiedAction::RemoveRecoveryPassword => self.state.error = None,
        }
    }

    fn set_verification_error(&mut self, error: PasswordValidationError) {
        if let Some(prompt) = self.state.verification.as_mut() {
            prompt.error = Some(error.message().to_string());
            prompt.submitting = false;
        }
    }

    /// Runs the OS check without a dialog, for automatic mode.
    fn verify_and_retry(
        &mut self,
        purpose: VerificationPurpose,
        password: Option<String>,
        action: PendingVerifiedAction,
        cx: &mut Context<Self>,
    ) {
        self.state.busy_action = Some(VaultAction::VerifyUser);
        self.state.error = None;
        self.verify_user(purpose, password, Some(action), cx);
    }

    fn verify_user(
        &mut self,
        purpose: VerificationPurpose,
        password: Option<String>,
        action: Option<PendingVerifiedAction>,
        cx: &mut Context<Self>,
    ) {
        let verifier = self.services.shared.platform.verification.clone();
        let handle = self.runtime().spawn(actions::verify_user(
            self.secrets(),
            verifier,
            purpose,
            password,
        ));
        self.spawn(cx, handle, move |this, result, cx| match result {
            Ok(()) => {
                this.state.verification = None;
                this.state.busy_action = None;
                this.clear_password_inputs_pending = true;
                if let Some(action) = action {
                    this.run_verified(action, cx);
                }
            }
            Err(error) if error == CANCELED => {
                // Backing out is not a failure, so nothing is reported.
                this.state.verification = None;
                this.state.busy_action = None;
                this.state.reveal_error = None;
                this.state.error = None;
            }
            Err(error) => {
                if let Some(prompt) = this.state.verification.as_mut() {
                    prompt.submitting = false;
                    prompt.error = Some(error);
                } else {
                    this.state.busy_action = None;
                    this.surface_verification_error(error, action.as_ref());
                }
            }
        });
    }

    /// Puts a failed verification where the operation that asked reports its
    /// own problems, so a saved password and an export each keep their line.
    fn surface_verification_error(
        &mut self,
        error: String,
        action: Option<&PendingVerifiedAction>,
    ) {
        match action {
            Some(PendingVerifiedAction::RevealSecret(_)) => {
                self.state.reveal_error = Some(error);
            }
            Some(PendingVerifiedAction::ExportVaultKey { .. }) => {
                self.state.vault_keys_error = Some(error);
            }
            _ => self.state.error = Some(error),
        }
    }

    /// Runs the operation the verification was made for.
    fn run_verified(&mut self, action: PendingVerifiedAction, cx: &mut Context<Self>) {
        match action {
            PendingVerifiedAction::RevealSecret(key) => self.reveal_key(key, cx),
            PendingVerifiedAction::RemoveRecoveryPassword => self.remove_recovery_password(cx),
            PendingVerifiedAction::ExportVaultKey {
                id,
                path,
                has_certificate,
            } => self.export_key(id, path, has_certificate, cx),
        }
    }

    /// Removes the recovery password, asking for verification when the core
    /// requires it.
    pub(super) fn remove_recovery_password(&mut self, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RemoveRecovery) {
            return;
        }
        let handle = self
            .runtime()
            .spawn(actions::remove_master_password(self.secrets()));
        self.spawn(cx, handle, |this, result, cx| {
            this.state.busy_action = None;
            match result {
                Ok(status) => {
                    this.state.status = status;
                    this.state.status_loaded = true;
                    this.state.error = None;
                    this.show_notice(keys::security::RECOVERY_REMOVED, None, cx);
                    this.reload(cx);
                }
                Err(error) => {
                    let action = PendingVerifiedAction::RemoveRecoveryPassword;
                    if !this.handle_verification_required(&error, action, cx) {
                        this.state.error = Some(error);
                    }
                }
            }
        });
    }
}
