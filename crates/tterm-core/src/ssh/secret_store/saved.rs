//! The saved passwords linked to current profiles, as the security settings
//! list them.
//!
//! The same functions back the Tauri commands and the native client, so a
//! password is listed, shown and deleted under the same rules in both.

use std::collections::HashSet;

use serde::Serialize;

use super::types::SecretStoreState;
use super::verification::VerificationPurpose;
use crate::core::blocking::run_blocking;

/// One saved password linked to a current profile, as the settings list it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedSecretEntry {
    pub key: String,
    pub profile_id: String,
    pub profile_name: String,
    pub label: String,
    pub kind: String,
}

/// Lists the saved passwords that belong to current profiles, without the
/// secrets themselves.
pub fn list_saved_secrets(state: &SecretStoreState) -> Result<Vec<SavedSecretEntry>, String> {
    let saved = state.saved_keys()?.into_iter().collect::<HashSet<_>>();
    let mut entries = Vec::new();
    for summary in crate::profiles::storage::saved_secret_summaries()? {
        if saved.contains(&summary.key) {
            entries.push(SavedSecretEntry {
                key: summary.key,
                profile_id: summary.profile_id,
                profile_name: summary.profile_name,
                label: summary.label,
                kind: summary.kind,
            });
        }
    }

    entries.sort_by(|left, right| {
        left.profile_name
            .to_lowercase()
            .cmp(&right.profile_name.to_lowercase())
            .then_with(|| left.kind.cmp(&right.kind))
            .then_with(|| left.key.cmp(&right.key))
    });
    entries.dedup_by(|left, right| left.key == right.key);
    Ok(entries)
}

/// Shows one saved password, after confirming it is the user when this device
/// asks for that.
pub fn get_saved_secret(state: &SecretStoreState, key: &str) -> Result<String, String> {
    let key = checked_key(key)?;
    if !state.unlocked()? {
        return Err("Saved passwords are locked. Unlock them first.".to_string());
    }
    state.require_verification(VerificationPurpose::Reveal)?;
    state
        .get_password(key)?
        .ok_or_else(|| "Saved password is no longer available.".to_string())
}

/// Deletes one saved password linked to a current profile.
pub fn delete_saved_secret(state: &SecretStoreState, key: &str) -> Result<bool, String> {
    let key = checked_key(key)?;
    state.delete_password(key)
}

/// Trims the key and refuses one that no current profile uses, so the
/// settings can only reach passwords they list.
fn checked_key(key: &str) -> Result<&str, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Secret key is required".to_string());
    }
    // Reading the profile summaries also validates the key against the
    // current list, which excludes secrets left behind by deleted profiles.
    let allowed = crate::profiles::storage::saved_secret_keys()?
        .into_iter()
        .any(|candidate| candidate == key);
    if !allowed {
        return Err("Saved secret is not linked to a current profile.".to_string());
    }
    Ok(key)
}

/// Lists the saved passwords off the UI thread.
pub async fn list_saved_secrets_service(
    state: SecretStoreState,
) -> Result<Vec<SavedSecretEntry>, String> {
    run_blocking(move || list_saved_secrets(&state)).await
}

/// Shows one saved password off the UI thread.
pub async fn get_saved_secret_service(
    state: SecretStoreState,
    key: String,
) -> Result<String, String> {
    run_blocking(move || get_saved_secret(&state, &key)).await
}

/// Deletes one saved password off the UI thread.
pub async fn delete_saved_secret_service(
    state: SecretStoreState,
    key: String,
) -> Result<bool, String> {
    run_blocking(move || delete_saved_secret(&state, &key)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_key_is_refused_before_any_lookup() {
        let state = SecretStoreState::new();
        assert_eq!(
            get_saved_secret(&state, " "),
            Err("Secret key is required".to_string())
        );
    }
}
