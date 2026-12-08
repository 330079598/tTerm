//! What the startup unlock prompt decides, and what it reports back.
//!
//! The decision rule mirrors `useStartupVaultUnlock` in the React client: the
//! prompt appears when saved passwords are locked and a password can open
//! them, and every SSH connection waits until the prompt resolves.

use tterm_core::ssh::secret_store::types::SecretBackendStatus;

/// Why the prompt is on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartupUnlockVariant {
    /// The startup prompt, which holds the restored SSH tabs and the auto
    /// tunnels until it resolves.
    #[default]
    Startup,
    /// A prompt opened on behalf of an action the user just asked for.
    Action,
}

/// What the prompt reports to whoever mounts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupUnlockEvent {
    /// Saved passwords are unlocked; `migrated` says the old vault was moved.
    Unlocked { migrated: bool },
    /// The user skipped or cancelled the prompt.
    Dismissed,
}

/// Whether the window should ask for a password before saved passwords are
/// used.
///
/// Saved passwords need a password when the old vault is still waiting for its
/// password, or when a master password exists and either the system credential
/// store lost its key or password mode asks for the password at startup. A
/// dismissed prompt stays dismissed for the rest of the window's life.
pub fn should_prompt_startup_vault_unlock(
    status: &SecretBackendStatus,
    prompt_unlock_on_startup: bool,
    dismissed: bool,
) -> bool {
    !status.unlocked
        && !dismissed
        && (status.migration_pending
            || (status.has_master_password
                && (status.storage_mode == "system"
                    || (status.storage_mode == "password" && prompt_unlock_on_startup))))
}
