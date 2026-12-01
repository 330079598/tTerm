//! Locked-vault observation and the explicit unlock prompt.
//!
//! Passive work, such as listing remote backups, may discover that saved
//! passwords are locked. That must never open a prompt by itself: the user did
//! not ask for it and the page load may only be a side effect. Only
//! [`VaultUiState::start_unlock`], called from a user action, opens the prompt.
//!
//! [`load_vault_status`] and [`unlock_vault`] mirror the Tauri commands. Both
//! run the blocking secret-store work off the main thread.

use std::path::PathBuf;

use zeroize::Zeroizing;

use tterm_core::core::blocking::run_blocking;
use tterm_core::ssh::secret_store::types::{
    SecretBackendStatus, SecretStoreState, VaultPasswordInput,
};

/// Matches `LOCKED` in the core secret store and `VAULT_LOCKED` in the React
/// frontend. The core does not export its constant.
pub(crate) const VAULT_LOCKED: &str = "Saved passwords are locked. Unlock them first.";

const MEMORY_STORAGE_MODE: &str = "memory";

/// Reads the current vault status without blocking the UI thread.
pub(crate) async fn load_vault_status(
    secret_state: SecretStoreState,
) -> Result<SecretBackendStatus, String> {
    // Startup may still be waiting on a credential-store prompt.
    run_blocking(move || secret_state.get_status()).await
}

/// Unlocks the vault, or finishes a migration waiting for the old password.
///
/// The typed password is zeroized locally and again by the core, which wraps
/// the input it receives.
pub(crate) async fn unlock_vault(
    secret_state: SecretStoreState,
    data_dir: PathBuf,
    password: String,
) -> Result<SecretBackendStatus, String> {
    let password = Zeroizing::new(password);
    // Key derivation takes a noticeable moment; keep it off the UI thread.
    run_blocking(move || {
        secret_state.unlock(
            &data_dir,
            VaultPasswordInput {
                password: password.as_str().to_owned(),
            },
        )
    })
    .await
}

/// Whether an error means saved passwords are locked.
///
/// The core prefix may vary, so this follows the Tauri frontend and checks
/// for the locked sentence anywhere in the message.
pub(crate) fn is_vault_locked_error(error: &str) -> bool {
    error.contains(VAULT_LOCKED)
}

/// The action to run once an explicit unlock succeeds.
///
/// Each remote variant carries every parameter the operation needs, so the
/// retry reruns exactly the operation the user asked for: it never reopens a
/// picker and never narrows a batch delete to one file. File names stay in
/// the order the operation saw them, which keeps a batch retry faithful to the
/// selection it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VaultRetry {
    ListRemoteBackups,
    TestWebDav,
    UploadWebDav,
    RestoreRemoteBackup {
        file_name: String,
    },
    SaveRemoteBackup {
        file_name: String,
        output_path: PathBuf,
    },
    DeleteRemoteBackups {
        file_names: Vec<String>,
    },
    Sync,
}

/// Identifies one in-flight unlock attempt.
///
/// A completion that arrives after this guard's attempt was cancelled or
/// replaced is ignored, so the guard is neither copyable nor cloneable.
#[derive(Debug)]
pub(crate) struct VaultUnlockAttempt {
    attempt: u64,
}

/// The migration page's locked-vault state.
///
/// Fields stay private: integration reads them through the accessors and
/// changes them only through the transitions below.
#[derive(Debug, Default)]
pub(crate) struct VaultUiState {
    status: Option<SecretBackendStatus>,
    prompt_visible: bool,
    busy: bool,
    error: Option<String>,
    retry: Option<VaultRetry>,
    attempt: u64,
}

impl VaultUiState {
    /// The last status loaded from the core.
    pub(crate) fn status(&self) -> Option<&SecretBackendStatus> {
        self.status.as_ref()
    }

    /// Whether saved passwords are locked in a mode that can persist them.
    ///
    /// Memory mode reports `unlocked: false` without a lock, so it is never
    /// treated as locked.
    pub(crate) fn is_locked(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| !status.unlocked && status.storage_mode != MEMORY_STORAGE_MODE)
    }

    /// Whether entered saved passwords are readable right now.
    pub(crate) fn is_unlocked(&self) -> bool {
        self.status.as_ref().is_some_and(|status| status.unlocked)
    }

    /// Whether typing a password here can unlock or migrate the vault.
    ///
    /// This is the Tauri frontend's `vaultUnlockable`: memory mode has nothing
    /// to unlock, and another mode needs either a migration or a master
    /// password that can recover it.
    pub(crate) fn can_unlock(&self) -> bool {
        self.status.as_ref().is_some_and(unlockable)
    }

    /// Whether a locked vault cannot be unlocked here.
    ///
    /// The view then points at Settings > Security instead of offering a
    /// password prompt.
    pub(crate) fn needs_settings_hint(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| !unlockable(status))
    }

    /// Whether the unlock prompt is open.
    pub(crate) fn prompt_visible(&self) -> bool {
        self.prompt_visible
    }

    /// Whether an unlock attempt is waiting for the core.
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }

    /// The last unlock failure, if any.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The action a successful unlock should run, without consuming it.
    pub(crate) fn retry_target(&self) -> Option<&VaultRetry> {
        self.retry.as_ref()
    }

    /// Recognizes a locked error from passive work without opening the prompt.
    ///
    /// A retry target is retained so a later explicit unlock can run it, but
    /// the view stays as it was. Returns whether `error` is a locked error.
    pub(crate) fn observe_locked_error(&mut self, error: &str, retry: Option<VaultRetry>) -> bool {
        if !is_vault_locked_error(error) {
            return false;
        }
        self.retain_retry(retry);
        true
    }

    /// Opens the prompt for an explicit user action.
    ///
    /// `retry` is the action to run after unlocking. Passing `None` keeps an
    /// already known target, so a passive observation followed by the user's
    /// unlock still runs it. Returns whether the prompt opened.
    pub(crate) fn start_unlock(&mut self, retry: Option<VaultRetry>) -> bool {
        if self.busy || !self.can_unlock() {
            return false;
        }
        self.retain_retry(retry);
        self.prompt_visible = true;
        self.error = None;
        true
    }

    /// Closes the prompt and discards this attempt's completion.
    ///
    /// The retry target is dropped too: the user cancelled the action that
    /// needed it, so finishing it later would be surprising.
    pub(crate) fn cancel_unlock(&mut self) {
        self.prompt_visible = false;
        self.busy = false;
        self.error = None;
        self.retry = None;
        self.invalidate_attempt();
    }

    /// Marks the submitted attempt busy and returns its completion guard.
    ///
    /// Integration uses [`Self::submit_unlock`]; this is the state transition
    /// shared with programmatic callers that do not go through the prompt.
    pub(crate) fn begin_unlock(&mut self) -> Option<VaultUnlockAttempt> {
        if self.busy || !self.can_unlock() {
            return None;
        }
        self.busy = true;
        self.error = None;
        self.invalidate_attempt();
        Some(VaultUnlockAttempt {
            attempt: self.attempt,
        })
    }

    /// Starts the attempt for the prompt's submit button.
    pub(crate) fn submit_unlock(&mut self) -> Option<VaultUnlockAttempt> {
        if !self.prompt_visible {
            return None;
        }
        self.begin_unlock()
    }

    /// Applies the result of an unlock attempt.
    ///
    /// A result from an older attempt is ignored, so cancelling and reopening
    /// the prompt cannot let the first completion win. A successful result
    /// closes the prompt and consumes the retry target, which is returned for
    /// integration to run.
    pub(crate) fn finish_unlock(
        &mut self,
        attempt: VaultUnlockAttempt,
        result: Result<SecretBackendStatus, String>,
    ) -> Option<VaultRetry> {
        if attempt.attempt != self.attempt {
            return None;
        }
        self.busy = false;
        match result {
            Ok(status) => {
                self.prompt_visible = false;
                self.error = None;
                self.apply_status(status)
            }
            Err(error) => {
                // Keep the prompt open so the user can correct the password.
                self.error = Some(error);
                None
            }
        }
    }

    /// Stores a fresh status without ever opening the prompt.
    ///
    /// Unlocking elsewhere, such as in Settings or at startup, makes the
    /// prompt unnecessary and releases its retry target. A status that can no
    /// longer unlock here discards both.
    pub(crate) fn apply_status(&mut self, status: SecretBackendStatus) -> Option<VaultRetry> {
        let unlocked = status.unlocked;
        let usable = unlockable(&status);
        let can_persist = status.storage_mode != MEMORY_STORAGE_MODE;
        self.status = Some(status);

        if unlocked {
            if self.busy {
                self.invalidate_attempt();
            }
            self.busy = false;
            self.prompt_visible = false;
            self.error = None;
            return self.take_retry();
        }

        if !can_persist || !usable {
            if self.busy {
                self.invalidate_attempt();
            }
            self.busy = false;
            self.prompt_visible = false;
            self.error = None;
            self.retry = None;
        }
        None
    }

    /// Takes the retry target so it can run exactly once.
    pub(crate) fn take_retry(&mut self) -> Option<VaultRetry> {
        self.retry.take()
    }

    /// Replaces the retry target when one is supplied.
    ///
    /// Returns whether a target was stored; `None` leaves the current one in
    /// place.
    pub(crate) fn retain_retry(&mut self, retry: Option<VaultRetry>) -> bool {
        let Some(retry) = retry else {
            return false;
        };
        self.retry = Some(retry);
        true
    }

    fn invalidate_attempt(&mut self) {
        self.attempt = self.attempt.wrapping_add(1);
    }
}

fn unlockable(status: &SecretBackendStatus) -> bool {
    status.storage_mode != MEMORY_STORAGE_MODE
        && (status.migration_pending || status.has_master_password)
}

#[cfg(test)]
mod tests;
