//! User data the web view used to keep in localStorage.
//!
//! Each value is one `app_meta` row under a `frontend.` key. Only the keys in
//! this module are accepted, so the commands are not a general key-value
//! store. The first start after the upgrade copies the localStorage values
//! into the database. Later starts compare a per-key fingerprint with the
//! old copy, importing it again if an older version changed it, and every
//! new value is written back to localStorage so a rollback sees it too.
//!
//! The GPUI build shares these rows and must follow the same contract. It
//! must not delete a `frontend.` row: clearing a value means writing the
//! empty value with the same shape (an empty array, `null` where the shape
//! allows it, or `false`). It must not write `frontend.migrated` or any
//! `frontend.synced.*` fingerprint; a marker without the matching
//! fingerprints makes a later Tauri start import stale localStorage values.
//! If the marker exists and one of these rows is missing or cannot be parsed,
//! the next Tauri start reimports that key from localStorage.
//!
//! Removing the localStorage originals is planned for 0.10.0, one release
//! after the 0.9.0 transition build, once users have had time to upgrade.

use crate::core::blocking::run_blocking;
use crate::db::meta;
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Set once the localStorage values were handed over or found unnecessary.
const MIGRATED_KEY: &str = "frontend.migrated";
const MIGRATION_VERSION: u32 = 1;

/// The `app_meta` key the WebView keeps the recent commands under.
pub const FRONTEND_RECENT_COMMANDS_KEY: &str = "frontend.recent_commands";
/// The `app_meta` key the WebView keeps the recent quick connections under.
pub const FRONTEND_RECENT_QUICK_CONNECTIONS_KEY: &str = "frontend.recent_quick_connections";

/// The command key, its `app_meta` key and the row last synced to localStorage.
const STATE_KEYS: [(&str, &str, &str); 9] = [
    (
        "recentCommands",
        FRONTEND_RECENT_COMMANDS_KEY,
        "frontend.synced.recent_commands",
    ),
    (
        "recentQuickConnections",
        FRONTEND_RECENT_QUICK_CONNECTIONS_KEY,
        "frontend.synced.recent_quick_connections",
    ),
    (
        "recentProfiles",
        "frontend.recent_profiles",
        "frontend.synced.recent_profiles",
    ),
    (
        "sftpColumnWidths",
        "frontend.sftp_column_widths",
        "frontend.synced.sftp_column_widths",
    ),
    (
        "sftpView",
        "frontend.sftp_view",
        "frontend.synced.sftp_view",
    ),
    (
        "serialSendEcho",
        "frontend.serial_send_echo",
        "frontend.synced.serial_send_echo",
    ),
    (
        "commandComposerOpen",
        "frontend.command_composer_open",
        "frontend.synced.command_composer_open",
    ),
    (
        "commandComposerLineByLine",
        "frontend.command_composer_line_by_line",
        "frontend.synced.command_composer_line_by_line",
    ),
    (
        "replayView",
        "frontend.replay_view",
        "frontend.synced.replay_view",
    ),
];

/// The keys an old or new backup's `frontendState` carries. The backup format
/// keeps only these five; the other user data is stored but not backed up.
pub(crate) const BACKUP_KEYS: [(&str, &str); 5] = [
    ("recentCommands", FRONTEND_RECENT_COMMANDS_KEY),
    (
        "recentQuickConnections",
        FRONTEND_RECENT_QUICK_CONNECTIONS_KEY,
    ),
    ("recentProfiles", "frontend.recent_profiles"),
    ("sftpColumnWidths", "frontend.sftp_column_widths"),
    ("sftpView", "frontend.sftp_view"),
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MigrationMarker {
    version: u32,
    migrated_at: i64,
}

fn state_key(key: &str) -> Option<&'static str> {
    STATE_KEYS
        .iter()
        .find(|(name, _, _)| *name == key)
        .map(|(_, storage_key, _)| *storage_key)
}

fn fingerprint_key(key: &str) -> Option<&'static str> {
    STATE_KEYS
        .iter()
        .find(|(name, _, _)| *name == key)
        .map(|(_, _, fingerprint_key)| *fingerprint_key)
}

fn canonical(value: &Value) -> Result<String, String> {
    serde_json::to_string(value)
        .map_err(|error| format!("Failed to encode frontend state for comparison: {error}"))
}

fn has_valid_shape(key: &str, value: &Value) -> bool {
    match key {
        "recentCommands" | "recentQuickConnections" | "recentProfiles" => value.is_array(),
        "sftpColumnWidths" => value.is_array() || value.is_null(),
        "serialSendEcho" => value
            .as_array()
            .is_some_and(|items| items.iter().all(Value::is_string)),
        "sftpView" | "replayView" => value.is_object() || value.is_null(),
        "commandComposerOpen" | "commandComposerLineByLine" => value.is_boolean(),
        _ => false,
    }
}

/// Every stored value that still has the expected shape, by command key.
pub(crate) fn read_all(connection: &Connection) -> Result<BTreeMap<String, Value>, String> {
    let mut state = BTreeMap::new();
    for (key, storage_key, _) in STATE_KEYS {
        if let Some(value) = stored_value(connection, key, storage_key)? {
            state.insert(key.to_string(), value);
        }
    }
    Ok(state)
}

fn stored_value(
    connection: &Connection,
    key: &str,
    storage_key: &str,
) -> Result<Option<Value>, String> {
    let Some(value) = meta::get::<Value>(connection, storage_key)? else {
        return Ok(None);
    };
    Ok(has_valid_shape(key, &value).then_some(value))
}

fn store_fingerprint(connection: &Connection, key: &str, value: &Value) -> Result<(), String> {
    let fingerprint_key =
        fingerprint_key(key).ok_or_else(|| format!("Unknown frontend state key '{key}'."))?;
    meta::set(connection, fingerprint_key, &canonical(value)?)
}

/// The five fields a backup carries, with the defaults older backups had.
pub(crate) fn backup_state(connection: &Connection) -> Result<Value, String> {
    let mut state = read_all(connection)?;
    Ok(json!({
        "recentCommands": state.remove("recentCommands").unwrap_or_else(|| json!([])),
        "recentQuickConnections": state.remove("recentQuickConnections").unwrap_or_else(|| json!([])),
        "recentProfiles": state.remove("recentProfiles").unwrap_or_else(|| json!([])),
        "sftpColumnWidths": state.remove("sftpColumnWidths").unwrap_or(Value::Null),
        "sftpView": state.remove("sftpView").unwrap_or(Value::Null),
    }))
}

/// Writes the fields a backup carries into the database. Fields that are
/// absent stay as this device has them, as the old localStorage restore did.
pub(crate) fn apply_backup_state(connection: &Connection, state: &Value) -> Result<(), String> {
    let Some(fields) = state.as_object() else {
        return Ok(());
    };
    for (key, storage_key) in BACKUP_KEYS {
        let Some(value) = fields.get(key) else {
            continue;
        };
        // The old localStorage restore left the device's value alone when a
        // backup had no value for a field.
        if !value.is_null() && has_valid_shape(key, value) {
            meta::set(connection, storage_key, value)?;
        }
    }
    Ok(())
}

/// Imports the values localStorage has on the first start, once. Existing
/// backend rows win on that first start: without a marker they can only have
/// come from GPUI or from an import in a degraded session, so they are newer
/// than the 0.8.x copy. Only missing keys are filled from localStorage.
fn migrate(
    connection: &Connection,
    legacy: &HashMap<String, String>,
) -> Result<BTreeMap<String, Value>, String> {
    let mut requested = HashMap::with_capacity(legacy.len());
    for (key, raw) in legacy {
        if state_key(key).is_none() {
            eprintln!("Ignoring unknown frontend state key '{key}' from localStorage.");
            continue;
        }
        requested.insert(key.as_str(), raw.as_str());
    }

    let migrated = meta::contains(connection, MIGRATED_KEY)?;
    for (key, storage_key, _) in STATE_KEYS {
        let Some(raw) = requested.get(key) else {
            if !migrated && let Some(stored) = stored_value(connection, key, storage_key)? {
                store_fingerprint(connection, key, &stored)?;
            }
            continue;
        };
        let parsed = serde_json::from_str::<Value>(raw)
            .ok()
            .filter(|value| has_valid_shape(key, value));
        let stored = stored_value(connection, key, storage_key)?;
        let Some(value) = parsed else {
            if !migrated && let Some(stored) = stored {
                store_fingerprint(connection, key, &stored)?;
            }
            continue;
        };
        if !migrated {
            if let Some(stored) = stored.as_ref() {
                store_fingerprint(connection, key, stored)?;
            } else {
                meta::set(connection, storage_key, &value)?;
                store_fingerprint(connection, key, &value)?;
            }
            continue;
        }

        let fingerprint_key =
            fingerprint_key(key).ok_or_else(|| format!("Unknown frontend state key '{key}'."))?;
        let canonical_value = canonical(&value)?;
        let fingerprint = meta::get::<String>(connection, fingerprint_key)?;
        if stored.is_some() && fingerprint.as_deref() == Some(&canonical_value) {
            continue;
        }
        if stored.as_ref() == Some(&value) {
            store_fingerprint(connection, key, &value)?;
            continue;
        }
        if stored.is_none() {
            eprintln!(
                "Re-importing frontend state '{key}' because the stored value is missing or invalid."
            );
        } else if fingerprint.as_deref() != Some(&canonical_value) {
            eprintln!(
                "Re-importing frontend state '{key}' from localStorage after an older version changed it."
            );
        }
        if stored.as_ref() != Some(&value) {
            meta::set(connection, storage_key, &value)?;
        }
        store_fingerprint(connection, key, &value)?;
    }

    if !migrated {
        meta::set(
            connection,
            MIGRATED_KEY,
            &MigrationMarker {
                version: MIGRATION_VERSION,
                migrated_at: chrono::Utc::now().timestamp_millis(),
            },
        )?;
    }
    read_all(connection)
}

fn write_synced_value(connection: &Connection, key: &str, value: &Value) -> Result<(), String> {
    let storage_key =
        state_key(key).ok_or_else(|| format!("Unknown frontend state key '{key}'."))?;
    if !has_valid_shape(key, value) {
        return Err(format!(
            "Frontend state '{key}' has a value with the wrong type."
        ));
    }
    meta::set(connection, storage_key, value)
}

fn acknowledge_synced_value(
    connection: &Connection,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let storage_key =
        state_key(key).ok_or_else(|| format!("Unknown frontend state key '{key}'."))?;
    if stored_value(connection, key, storage_key)?.as_ref() != Some(value) {
        return Err(format!(
            "Frontend state '{key}' changed before its localStorage copy was written."
        ));
    }
    store_fingerprint(connection, key, value)
}

/// Reads one value by its command key, for the clients that share these rows
/// instead of going through the WebView's sync commands.
pub fn read_value(connection: &Connection, key: &str) -> Result<Option<Value>, String> {
    let storage_key =
        state_key(key).ok_or_else(|| format!("Unknown frontend state key '{key}'."))?;
    stored_value(connection, key, storage_key)
}

/// Writes one value by its command key.
///
/// This is the same whitelist and shape check the WebView's write command
/// uses: a key outside the whitelist or a value of the wrong type is rejected,
/// an existing row is replaced in place and never deleted, and neither
/// `frontend.migrated` nor a `frontend.synced.*` fingerprint is touched.
pub fn write_value(connection: &Connection, key: &str, value: &Value) -> Result<(), String> {
    write_synced_value(connection, key, value)
}

/// Reads one value from the app database.
pub fn load_value(key: &str) -> Result<Option<Value>, String> {
    crate::db::read(|connection| read_value(connection, key))
}

/// Writes one value to the app database.
pub fn save_value(key: &str, value: &Value) -> Result<(), String> {
    crate::db::write(|transaction| write_value(transaction, key, value))
}

/// Whether the localStorage values were already handed over.
pub fn is_migrated(connection: &Connection) -> Result<bool, String> {
    meta::contains(connection, MIGRATED_KEY)
}

/// Whether the database holds user data an older version wrote, so a first
/// start cannot assume an empty install.
pub fn has_legacy_user_data(connection: &Connection) -> Result<bool, String> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM profiles) \
             OR EXISTS(SELECT 1 FROM saved_commands) \
             OR EXISTS(SELECT 1 FROM custom_themes) \
             OR EXISTS(SELECT 1 FROM proxies)",
            [],
            |row| row.get(0),
        )
        .map_err(crate::db::sql_error("Failed to read user data"))
}

pub(crate) fn backup_state_for_app() -> Result<Value, String> {
    crate::db::read(backup_state)
}

/// Writes one value. A key outside the whitelist is rejected.
pub async fn write_frontend_state_service(key: String, value: Value) -> Result<(), String> {
    run_blocking(move || {
        crate::db::write(|transaction| write_synced_value(transaction, &key, &value))
    })
    .await
}

/// Records that the value is now also in localStorage. The frontend calls
/// this only after the old-format copy was written, so a failed copy leaves
/// the previous fingerprint in place and the backend stays authoritative.
pub async fn acknowledge_frontend_state_sync_service(
    key: String,
    value: Value,
) -> Result<(), String> {
    run_blocking(move || {
        crate::db::write(|transaction| acknowledge_synced_value(transaction, &key, &value))
    })
    .await
}

/// Reads every stored value at startup.
pub async fn load_frontend_state_service() -> Result<BTreeMap<String, Value>, String> {
    run_blocking(|| crate::db::read(read_all)).await
}

/// Hands the raw localStorage values over on the first start, then returns
/// everything stored. Once the marker exists the legacy values are ignored.
pub async fn migrate_frontend_state_service(
    legacy: HashMap<String, String>,
) -> Result<BTreeMap<String, Value>, String> {
    run_blocking(move || crate::db::write(|transaction| migrate(transaction, &legacy))).await
}

/// Collects the `app_meta` keys an import of the backup's frontend state may
/// change, for the rollback snapshot.
pub(crate) fn backup_meta_keys() -> impl Iterator<Item = &'static str> {
    BACKUP_KEYS.iter().map(|(_, storage_key)| *storage_key)
}

#[cfg(test)]
mod tests;
