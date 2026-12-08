//! One-time migration of the data older versions kept outside the app
//! directories.
//!
//! The migration copies or merges the legacy JSON files into the config
//! directory and the old secret vault into the data directory. A client only
//! supplies the data directory; the config directory comes from
//! [`crate::config::paths`], which every client initializes at startup.

use crate::ssh::secret_store::legacy::{VAULT_CONFIG_FILE_NAME, VAULT_FILE_NAME};
use crate::ssh::secret_store::store;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

const MIGRATED_CONFIG_FILES: &[&str] = &[
    "config.json",
    "profiles.json",
    "profile_groups.json",
    "session.json",
    "ssh_known_hosts.json",
    "ssh_profiles.json",
    "sftp_directories.json",
];

/// Copies the files older versions kept under the legacy config directory into
/// the config directory, merging files that already exist, and moves the old
/// secret vault into `data_dir/secrets`.
pub fn migrate_legacy_config_files(data_dir: &Path) -> Result<(), String> {
    let new_dir = crate::config::paths::ensure_config_dir()?;
    let old_dir = crate::config::paths::legacy_config_path()?;

    if same_path(&new_dir, &old_dir) || !old_dir.exists() {
        return Ok(());
    }

    // Once the database holds this data, copying the old files over would only
    // leave files nothing reads.
    let database_holds_data = crate::db::legacy_import::legacy_json_imported();
    let database_holds_session = crate::session_restore::file_imported();
    for name in MIGRATED_CONFIG_FILES {
        if database_holds_data && crate::db::legacy_import::IMPORTED_FILES.contains(name) {
            continue;
        }
        if database_holds_session && *name == "session.json" {
            continue;
        }
        let old_path = old_dir.join(name);
        if !old_path.exists() {
            continue;
        }

        let new_path = new_dir.join(name);
        if let Some(parent) = new_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create migration target dir: {}", e))?;
        }

        if new_path.exists() {
            merge_migrated_config_file(name, &old_path, &new_path)?;
            continue;
        }

        std::fs::copy(&old_path, &new_path).map_err(|e| {
            format!(
                "Failed to migrate '{}' from '{}' to '{}': {}",
                name,
                old_path.display(),
                new_path.display(),
                e
            )
        })?;
    }

    migrate_legacy_secret_vault(
        &old_dir.join("secrets"),
        &data_dir.join("secrets"),
        crate::db::read(store::migrated)?,
    )
}

/// How long the `*.migrated` copies of files whose data moved into the
/// database are kept, in case something needs recovering.
const RETIRED_FILE_KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1_000;

/// Deletes the `*.migrated` copies kept once their data has been in the
/// database long enough, and the vault folder once it is empty.
pub fn remove_retired_files(data_dir: &Path) -> Result<(), String> {
    let now = chrono::Utc::now().timestamp_millis();
    let mut errors = remove_retired(
        &crate::config::paths::get_config_path()?,
        crate::db::legacy_import::IMPORTED_FILES,
        crate::db::legacy_import::legacy_json_imported_at(),
        now,
    );
    let secrets_dir = data_dir.join("secrets");
    let secrets_migrated_at = crate::db::read(store::migrated_at).unwrap_or(None);
    errors.extend(remove_retired(
        &secrets_dir,
        &[VAULT_FILE_NAME, VAULT_CONFIG_FILE_NAME],
        secrets_migrated_at,
        now,
    ));
    // Only removed when empty, so a vault still waiting for its password stays.
    if std::fs::read_dir(&secrets_dir).is_ok_and(|mut entries| entries.next().is_none())
        && let Err(error) = std::fs::remove_dir(&secrets_dir)
    {
        errors.push(format!("'{}': {error}", secrets_dir.display()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Deletes `<name>.migrated` in `dir` for each of `names` when `retired_at`
/// lies at least [`RETIRED_FILE_KEEP_MS`] before `now`. Returns the errors.
fn remove_retired(dir: &Path, names: &[&str], retired_at: Option<i64>, now: i64) -> Vec<String> {
    let Some(retired_at) = retired_at else {
        return Vec::new();
    };
    if now.saturating_sub(retired_at) < RETIRED_FILE_KEEP_MS {
        return Vec::new();
    }
    names
        .iter()
        .map(|name| dir.join(format!("{name}.migrated")))
        .filter(|path| path.exists())
        .filter_map(|path| {
            std::fs::remove_file(&path)
                .err()
                .map(|error| format!("'{}': {error}", path.display()))
        })
        .collect()
}

fn merge_migrated_config_file(name: &str, old_path: &Path, new_path: &Path) -> Result<(), String> {
    match name {
        "profiles.json" => merge_profiles_file(old_path, new_path),
        "profile_groups.json" => merge_profile_groups_file(old_path, new_path),
        "session.json" => merge_session_file(old_path, new_path),
        "ssh_known_hosts.json" => merge_known_hosts_file(old_path, new_path),
        "ssh_profiles.json" => merge_legacy_password_store_file(old_path, new_path),
        "sftp_directories.json" => merge_sftp_directory_store_file(old_path, new_path),
        _ => Ok(()),
    }
}

fn merge_profile_groups_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_groups = read_json_file::<Vec<String>>(old_path, "profile groups")?;
    let mut new_groups = read_json_file::<Vec<String>>(new_path, "profile groups")?;
    let mut changed = false;

    for group in old_groups {
        let group = group.trim();
        if group.is_empty() || new_groups.iter().any(|existing| existing == group) {
            continue;
        }

        new_groups.push(group.to_string());
        changed = true;
    }

    if changed {
        new_groups.sort_by_key(|group| group.to_lowercase());
        write_json_file(new_path, &new_groups, "profile groups")?;
    }

    Ok(())
}

fn merge_profiles_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_profiles =
        read_json_file::<Vec<crate::profiles::types::SavedProfile>>(old_path, "profiles")?;
    let mut new_profiles =
        read_json_file::<Vec<crate::profiles::types::SavedProfile>>(new_path, "profiles")?;
    let mut changed = false;

    for profile in old_profiles {
        let duplicate = new_profiles.iter().any(|existing| {
            existing.id == profile.id
                || (!profile.name.trim().is_empty() && existing.name == profile.name)
        });
        if !duplicate {
            new_profiles.push(profile);
            changed = true;
        }
    }

    if changed {
        write_json_file(new_path, &new_profiles, "profiles")?;
    }

    Ok(())
}

fn merge_session_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_session = read_json_file::<crate::session_restore::SessionData>(old_path, "session")?;
    let new_session = read_json_file::<crate::session_restore::SessionData>(new_path, "session")?;

    if old_session.last_saved > new_session.last_saved {
        write_json_file(new_path, &old_session, "session")?;
    }

    Ok(())
}

fn merge_known_hosts_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_store = read_json_file::<crate::ssh::store::KnownHostStore>(old_path, "known hosts")?;
    let mut new_store =
        read_json_file::<crate::ssh::store::KnownHostStore>(new_path, "known hosts")?;
    let mut changed = false;

    for entry in old_store.entries {
        let duplicate = new_store.entries.iter().any(|existing| {
            (entry.profile_id.is_some() && existing.profile_id == entry.profile_id)
                || (existing.profile_name == entry.profile_name
                    && existing.host == entry.host
                    && existing.port == entry.port
                    && existing.algorithm == entry.algorithm
                    && existing.fingerprint == entry.fingerprint)
        });
        if !duplicate {
            new_store.entries.push(entry);
            changed = true;
        }
    }

    if changed {
        write_json_file(new_path, &new_store, "known hosts")?;
    }

    Ok(())
}

fn merge_legacy_password_store_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_store = read_json_file::<crate::ssh::store::LegacySshPasswordStore>(
        old_path,
        "legacy SSH password store",
    )?;
    let mut new_store = read_json_file::<crate::ssh::store::LegacySshPasswordStore>(
        new_path,
        "legacy SSH password store",
    )?;
    let mut changed = false;

    for record in old_store.profiles {
        let duplicate = new_store
            .profiles
            .iter()
            .any(|existing| existing.profile_name == record.profile_name);
        if !duplicate {
            new_store.profiles.push(record);
            changed = true;
        }
    }

    if changed {
        write_json_file(new_path, &new_store, "legacy SSH password store")?;
    }

    Ok(())
}

fn merge_sftp_directory_store_file(old_path: &Path, new_path: &Path) -> Result<(), String> {
    let old_store =
        read_json_file::<crate::sftp::store::SftpDirectoryStore>(old_path, "SFTP directory store")?;
    let mut new_store =
        read_json_file::<crate::sftp::store::SftpDirectoryStore>(new_path, "SFTP directory store")?;
    let mut changed = false;

    for entry in old_store.entries {
        let duplicate = new_store.entries.iter().any(|existing| {
            existing.host == entry.host
                && existing.port == entry.port
                && existing.username == entry.username
        });
        if !duplicate {
            new_store.entries.push(entry);
            changed = true;
        }
    }

    if changed {
        write_json_file(new_path, &new_store, "SFTP directory store")?;
    }

    Ok(())
}

fn read_json_file<T>(path: &Path, label: &str) -> Result<T, String>
where
    T: DeserializeOwned,
{
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {} file '{}': {}", label, path.display(), e))?;
    serde_json::from_str(&content)
        .map_err(|e| format!("Failed to parse {} file '{}': {}", label, path.display(), e))
}

fn write_json_file<T>(path: &Path, value: &T, label: &str) -> Result<(), String>
where
    T: Serialize,
{
    let content = serde_json::to_string_pretty(value).map_err(|e| {
        format!(
            "Failed to serialize {} file '{}': {}",
            label,
            path.display(),
            e
        )
    })?;
    crate::config::atomic::atomic_write(path, content)
        .map_err(|e| format!("Failed to write {} file '{}': {}", label, path.display(), e))
}

fn migrate_legacy_secret_vault(
    old_secret_dir: &Path,
    new_secret_dir: &Path,
    already_migrated: bool,
) -> Result<(), String> {
    if already_migrated || same_path(new_secret_dir, old_secret_dir) || !old_secret_dir.exists() {
        return Ok(());
    }

    for name in [VAULT_FILE_NAME, VAULT_CONFIG_FILE_NAME] {
        let old_path = old_secret_dir.join(name);
        if !old_path.exists() {
            continue;
        }

        let new_path = new_secret_dir.join(name);
        if new_path.exists() {
            continue;
        }

        std::fs::create_dir_all(new_secret_dir)
            .map_err(|e| format!("Failed to create secret dir: {}", e))?;
        std::fs::copy(&old_path, &new_path).map_err(|e| {
            format!(
                "Failed to migrate '{}' from '{}' to '{}': {}",
                name,
                old_path.display(),
                new_path.display(),
                e
            )
        })?;
    }

    Ok(())
}

fn same_path(left: &Path, right: &Path) -> bool {
    normalize_path(left) == normalize_path(right)
}

fn normalize_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod retired_file_tests {
    use super::*;

    const DAY_MS: i64 = 24 * 60 * 60 * 1_000;

    #[test]
    fn migrated_vault_is_not_copied_back_on_restart() {
        let root = std::env::temp_dir().join(format!("tterm-vault-copy-{}", uuid::Uuid::new_v4()));
        let old = root.join("legacy");
        let new = root.join("current");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join(VAULT_FILE_NAME), "legacy vault").unwrap();
        migrate_legacy_secret_vault(&old, &new, false).unwrap();
        assert_eq!(
            std::fs::read(new.join(VAULT_FILE_NAME)).unwrap(),
            b"legacy vault"
        );
        std::fs::remove_dir_all(&new).unwrap();
        migrate_legacy_secret_vault(&old, &new, true).unwrap();
        assert!(!new.exists());
        assert!(old.join(VAULT_FILE_NAME).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn retired_copies_go_once_kept_long_enough() {
        let dir = std::env::temp_dir().join(format!("tterm-retired-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [
            "profiles.json.migrated",
            "tunnels.json.migrated",
            "profiles.json",
        ] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        let names = ["profiles.json", "tunnels.json", "missing.json"];
        let now = 100 * DAY_MS;
        let present = |name: &str| dir.join(name).exists();

        assert!(remove_retired(&dir, &names, None, now).is_empty());
        assert!(remove_retired(&dir, &names, Some(now - 29 * DAY_MS), now).is_empty());
        assert!(present("profiles.json.migrated") && present("tunnels.json.migrated"));

        assert!(remove_retired(&dir, &names, Some(now - 30 * DAY_MS), now).is_empty());
        assert!(!present("profiles.json.migrated") && !present("tunnels.json.migrated"));
        // Only the `.migrated` copies are touched.
        assert!(present("profiles.json"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
