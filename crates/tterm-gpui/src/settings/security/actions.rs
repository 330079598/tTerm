//! The core security services behind the settings page.
//!
//! Every call that touches the database, the credential store or the config
//! file runs on the shared runtime, so the window never waits on it. The
//! settings entity applies a result to its state only after these calls
//! return, which keeps a failed change from publishing an optimistic edit.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Entity, Task};
use zeroize::Zeroizing;

use tterm_core::core::blocking::run_blocking;
use tterm_core::ssh::key_vault::{
    self, ExportVaultKeyInput, RenameVaultKeyInput, SetVaultKeyCertificateInput, VaultKeyIdInput,
    VaultKeySummary,
};
use tterm_core::ssh::secret_store::saved::{self, SavedSecretEntry};
use tterm_core::ssh::secret_store::types::{
    ChangeVaultPasswordInput, SecretBackendStatus, SecretStoreState, VaultPasswordInput,
};
use tterm_core::ssh::secret_store::verification::VerificationPurpose;
use tterm_core::ssh::store::{KnownHostEntry, delete_known_host_entries, list_known_host_entries};
use tterm_platform::verification::UserVerification;

use crate::config_state::ConfigState;

use super::validation::ImportKeySubmission;

/// Everything the security page loads when it opens or the vault changes.
pub struct SecuritySnapshot {
    pub status: SecretBackendStatus,
    /// A failed list leaves an empty list, matching the web client.
    pub saved_secrets: Vec<SavedSecretEntry>,
    pub vault_keys: Result<Vec<VaultKeySummary>, String>,
    pub known_hosts: Result<Vec<KnownHostEntry>, String>,
}

/// Reads the vault status and every list the page shows.
pub async fn load_security_snapshot(secrets: SecretStoreState) -> Result<SecuritySnapshot, String> {
    let status_state = secrets.clone();
    let status = run_blocking(move || status_state.get_status()).await?;
    let saved_secrets = saved::list_saved_secrets_service(secrets.clone())
        .await
        .unwrap_or_default();
    let vault_keys = key_vault::list_vault_keys_service(secrets).await;
    let known_hosts = list_known_hosts().await;
    Ok(SecuritySnapshot {
        status,
        saved_secrets,
        vault_keys,
        known_hosts,
    })
}

/// Switches the storage mode, setting the first master password when asked.
pub async fn set_storage_mode(
    secrets: SecretStoreState,
    mode: String,
    password: Option<String>,
) -> Result<SecretBackendStatus, String> {
    run_blocking(move || {
        let password = password.map(Zeroizing::new);
        secrets.set_storage_mode(&mode, password.as_deref().map(String::as_str))
    })
    .await
}

/// Unlocks saved passwords, finishing a migration or restoring the credential
/// store key when that is what the mode needs.
pub async fn unlock_vault(
    secrets: SecretStoreState,
    data_dir: PathBuf,
    password: String,
) -> Result<SecretBackendStatus, String> {
    let password = Zeroizing::new(password);
    run_blocking(move || {
        secrets.unlock(
            &data_dir,
            VaultPasswordInput {
                password: password.as_str().to_owned(),
            },
        )
    })
    .await
}

/// Locks saved passwords and drops the verification grants.
pub async fn lock_vault(secrets: SecretStoreState) -> Result<SecretBackendStatus, String> {
    run_blocking(move || secrets.lock()).await
}

/// Tries the credential store again after automatic unlock failed.
pub async fn retry_system_unlock(secrets: SecretStoreState) -> Result<SecretBackendStatus, String> {
    run_blocking(move || secrets.retry_system_unlock()).await
}

/// Deletes the saved passwords that can no longer be decrypted.
pub async fn reset_saved_passwords(
    secrets: SecretStoreState,
) -> Result<SecretBackendStatus, String> {
    run_blocking(move || secrets.reset_saved_passwords()).await
}

/// Changes the master password, re-encrypting only its key wrap.
pub async fn change_vault_password(
    secrets: SecretStoreState,
    current_password: String,
    new_password: String,
) -> Result<SecretBackendStatus, String> {
    let current = Zeroizing::new(current_password);
    let new = Zeroizing::new(new_password);
    run_blocking(move || {
        secrets.change_master_password(ChangeVaultPasswordInput {
            current_password: current.as_str().to_owned(),
            new_password: new.as_str().to_owned(),
        })
    })
    .await
}

/// Sets a first master password or a recovery password while unlocked.
pub async fn set_master_password(
    secrets: SecretStoreState,
    password: String,
) -> Result<SecretBackendStatus, String> {
    let password = Zeroizing::new(password);
    run_blocking(move || secrets.set_master_password(&password)).await
}

/// Removes the recovery password in automatic mode.
pub async fn remove_master_password(
    secrets: SecretStoreState,
) -> Result<SecretBackendStatus, String> {
    run_blocking(move || secrets.remove_master_password()).await
}

/// Confirms the person at the keyboard, then allows the action that asked.
pub async fn verify_user(
    secrets: SecretStoreState,
    verifier: Arc<dyn UserVerification>,
    purpose: VerificationPurpose,
    password: Option<String>,
) -> Result<(), String> {
    let password = password.map(Zeroizing::new);
    run_blocking(move || {
        secrets.verify_user(
            verifier.as_ref(),
            purpose,
            password.as_deref().map(String::as_str),
        )
    })
    .await
}

/// Lists the saved passwords linked to current profiles.
pub async fn list_saved_secrets(
    secrets: SecretStoreState,
) -> Result<Vec<SavedSecretEntry>, String> {
    saved::list_saved_secrets_service(secrets).await
}

/// Shows one saved password after verification.
pub async fn reveal_saved_secret(secrets: SecretStoreState, key: String) -> Result<String, String> {
    saved::get_saved_secret_service(secrets, key).await
}

/// Deletes one saved password linked to a current profile.
pub async fn delete_saved_secret(secrets: SecretStoreState, key: String) -> Result<bool, String> {
    saved::delete_saved_secret_service(secrets, key).await
}

/// Deletes several saved passwords linked to current profiles.
pub async fn delete_saved_secrets(
    secrets: SecretStoreState,
    keys: Vec<String>,
) -> Result<usize, String> {
    saved::delete_saved_secrets_service(secrets, keys).await
}

/// Lists the SSH keys in the vault.
pub async fn list_vault_keys(secrets: SecretStoreState) -> Result<Vec<VaultKeySummary>, String> {
    key_vault::list_vault_keys_service(secrets).await
}

/// Imports a key from a file or the paste field.
pub async fn import_vault_key(
    secrets: SecretStoreState,
    submission: ImportKeySubmission,
) -> Result<VaultKeySummary, String> {
    match submission {
        ImportKeySubmission::File(input) => {
            key_vault::import_vault_key_service(secrets, input).await
        }
        ImportKeySubmission::Text(input) => {
            key_vault::import_vault_key_text_service(secrets, input).await
        }
    }
}

/// Renames one key in the vault.
pub async fn rename_vault_key(
    secrets: SecretStoreState,
    input: RenameVaultKeyInput,
) -> Result<VaultKeySummary, String> {
    key_vault::rename_vault_key_service(secrets, input).await
}

/// Sets, replaces or removes one key's certificate.
pub async fn set_vault_key_certificate(
    secrets: SecretStoreState,
    input: SetVaultKeyCertificateInput,
) -> Result<VaultKeySummary, String> {
    key_vault::set_vault_key_certificate_service(secrets, input).await
}

/// Deletes one key from the vault.
pub async fn delete_vault_key(
    secrets: SecretStoreState,
    input: VaultKeyIdInput,
) -> Result<bool, String> {
    key_vault::delete_vault_key_service(secrets, input).await
}

/// Deletes several keys from the vault.
pub async fn delete_vault_keys(
    secrets: SecretStoreState,
    ids: Vec<String>,
) -> Result<usize, String> {
    key_vault::delete_vault_keys_service(secrets, ids).await
}

/// Writes one key, and its certificate, back to key files.
pub async fn export_vault_key(
    secrets: SecretStoreState,
    input: ExportVaultKeyInput,
) -> Result<(), String> {
    key_vault::export_vault_key_service(secrets, input).await
}

/// Reads every trusted host key.
pub async fn list_known_hosts() -> Result<Vec<KnownHostEntry>, String> {
    run_blocking(|| tterm_core::db::read(list_known_host_entries)).await
}

/// Forgets the named trusted host keys and reports how many were removed.
pub async fn delete_known_hosts(ids: Vec<i64>) -> Result<usize, String> {
    run_blocking(move || {
        tterm_core::db::write(|transaction| delete_known_host_entries(transaction, &ids))
    })
    .await
}

/// Saves the startup unlock prompt through the live config state, so the
/// snapshot follows the config file a successful write produced.
pub fn save_prompt_unlock_on_startup(
    config: &Entity<ConfigState>,
    enabled: bool,
    cx: &mut App,
) -> Task<Result<(), String>> {
    config.update(cx, |state, cx| {
        state.save_prompt_unlock_vault_on_startup(enabled, cx)
    })
}
