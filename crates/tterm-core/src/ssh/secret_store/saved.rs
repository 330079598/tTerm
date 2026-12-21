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

/// Deletes several saved passwords linked to current profiles, all or none.
pub fn delete_saved_secrets(_state: &SecretStoreState, keys: &[String]) -> Result<usize, String> {
    if keys.is_empty() {
        return Ok(0);
    }

    // Check every key before deleting anything so a bad key leaves the whole
    // batch untouched.
    let mut trimmed = Vec::with_capacity(keys.len());
    for key in keys {
        let key = key.trim();
        if key.is_empty() {
            return Err("Secret key is required".to_string());
        }
        trimmed.push(key);
    }

    // Reading the profile summaries also validates the keys against the
    // current list, which excludes secrets left behind by deleted profiles.
    let allowed = crate::profiles::storage::saved_secret_keys()?
        .into_iter()
        .collect::<HashSet<_>>();
    let mut seen = HashSet::new();
    let mut validated = Vec::with_capacity(trimmed.len());
    for key in trimmed {
        if !allowed.contains(key) {
            return Err("Saved secret is not linked to a current profile.".to_string());
        }
        if seen.insert(key) {
            validated.push(key);
        }
    }

    crate::db::write(|transaction| super::store::delete_secrets(transaction, &validated))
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

/// Deletes several saved passwords off the UI thread.
pub async fn delete_saved_secrets_service(
    state: SecretStoreState,
    keys: Vec<String>,
) -> Result<usize, String> {
    run_blocking(move || delete_saved_secrets(&state, &keys)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::secret_store::crypto::SecretKey;
    use crate::ssh::secret_store::store;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn unique_prefix(test: &str) -> String {
        format!(
            "saved-batch-{test}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        )
    }

    fn profile(id: &str) -> crate::profiles::types::SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": id,
            "connection_type": "ssh",
            "host": "example.com",
            "port": 22,
            "username": "root",
            "auth_method": "password",
            "private_key_path": null
        }))
        .expect("profile fixture")
    }

    fn save_linked(prefix: &str, ids: &[&str], data_key: &SecretKey) {
        let _app = crate::services::test_support::app();
        for id in ids {
            let id = format!("{prefix}-{id}");
            let saved = profile(&id);
            crate::db::write(|transaction| {
                crate::profiles::storage::upsert_profile(transaction, &saved)?;
                store::put_secret(transaction, data_key, &id, "password")
            })
            .unwrap();
        }
    }

    fn has_secret(key: &str) -> bool {
        crate::db::read(store::secret_keys)
            .unwrap()
            .iter()
            .any(|candidate| candidate == key)
    }

    #[test]
    fn an_empty_key_is_refused_before_any_lookup() {
        let state = SecretStoreState::new();
        assert_eq!(
            get_saved_secret(&state, " "),
            Err("Secret key is required".to_string())
        );
    }

    #[test]
    fn deleting_no_saved_secrets_returns_zero() {
        let state = SecretStoreState::new();
        assert_eq!(delete_saved_secrets(&state, &[]), Ok(0));
    }

    #[test]
    fn a_bad_key_refuses_the_whole_batch() {
        let _app = crate::services::test_support::app();
        let prefix = unique_prefix("atomic");
        let data_key = SecretKey::generate();
        save_linked(&prefix, &["one", "two"], &data_key);
        let first = format!("{prefix}-one");
        let second = format!("{prefix}-two");
        let state = SecretStoreState::new();

        let error =
            delete_saved_secrets(&state, &[first.clone(), second.clone(), "   ".to_string()])
                .unwrap_err();
        assert_eq!(error, "Secret key is required");
        assert!(has_secret(&first));
        assert!(has_secret(&second));

        let error = delete_saved_secrets(
            &state,
            &[first.clone(), "not-linked-to-a-profile".to_string()],
        )
        .unwrap_err();
        assert_eq!(error, "Saved secret is not linked to a current profile.");
        assert!(has_secret(&first));
        assert!(has_secret(&second));
    }

    #[test]
    fn deletes_selected_saved_secrets_and_leaves_the_rest() {
        let _app = crate::services::test_support::app();
        let prefix = unique_prefix("delete");
        let data_key = SecretKey::generate();
        save_linked(&prefix, &["one", "two", "three"], &data_key);
        let first = format!("{prefix}-one");
        let second = format!("{prefix}-two");
        let third = format!("{prefix}-three");
        let unrelated = format!("{prefix}-unrelated");
        crate::db::write(|transaction| {
            store::put_secret(transaction, &data_key, &unrelated, "password")
        })
        .unwrap();
        let state = SecretStoreState::new();

        let deleted =
            delete_saved_secrets(&state, &[first.clone(), second.clone(), first.clone()]).unwrap();
        assert_eq!(deleted, 2);
        assert!(!has_secret(&first));
        assert!(!has_secret(&second));
        assert!(has_secret(&third));
        assert!(has_secret(&unrelated));
    }
}
