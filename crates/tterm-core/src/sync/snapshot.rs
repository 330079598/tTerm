//! This device's data as sync collections, and merged collections written
//! back. Records are normalized through the app's own types, so the local
//! side and the base compare equal when nothing changed, while fields added
//! by a newer tTerm on another device are kept in the remote document.

use crate::command_library::models::SavedCommand;
use crate::config::AppConfig;
use crate::db::sql_error;
use crate::profiles::types::{ProfileGroup, SavedProfile};
use crate::proxy::ProxyServer;
use crate::serial::history::SerialSend;
use crate::serial::history::store as serial_sends;
use crate::ssh::secret_store::{
    crypto::SecretKey as DataKey, store::delete_secret, store::get_secret, store::put_secret,
};
use crate::ssh::store::{KnownHostRecord, KnownHostStore};
use crate::sync::document::Collections;
use crate::sync::merge::{Collection, SyncRecord};
use crate::tunnel::types::TunnelRule;
use rusqlite::{Connection, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) const PROFILES: &str = "profiles";
pub(crate) const PROFILE_GROUPS: &str = "profileGroups";
pub(crate) const TUNNELS: &str = "tunnels";
pub(crate) const PROXIES: &str = "proxies";
pub(crate) const SECRETS: &str = "secrets";
pub(crate) const COMMANDS: &str = "commands";
pub(crate) const KNOWN_HOSTS: &str = "knownHosts";
pub(crate) const SETTINGS: &str = "settings";
pub(crate) const THEMES: &str = "themes";
/// What serial send bars sent; synced with the command library.
pub(crate) const SERIAL_SENDS: &str = "serialSends";

/// Where a record sits in its list; stored in the record so reordering syncs.
const POSITION: &str = "_position";
/// Fields of a saved command that change on every use and stay per device.
const COMMAND_LOCAL_FIELDS: [&str; 3] = ["useCount", "lastUsedAt", "updatedAt"];

/// Settings that mean the same on every device. Paths, fonts, shells,
/// display scale, renderer, key bindings (they differ by OS), bandwidth,
/// logging and update preferences stay per device.
pub(crate) const SYNCED_SETTINGS: &[&str] = &[
    "theme",
    "theme_follow_system",
    "theme_light",
    "theme_dark",
    "favorite_themes",
    "ui_style",
    "language",
    "font_size",
    "terminal_line_height",
    "terminal_letter_spacing",
    "cursor_style",
    "copy_on_select",
    "right_click_paste",
    "osc52_clipboard_write",
    "confirm_multiline_paste",
    "command_marks",
    "ssh_shell_integration",
    "scrollback_lines",
    "terminal_padding_left_px",
    "terminal_padding_right_px",
    "terminal_padding_bottom_px",
    "startup_session_restore_mode",
    "restore_terminal_content",
    "show_jump_host_connection_info",
    "sftp_paste_upload_enabled",
    "sftp_start_directory",
    "sftp_external_upload",
    "sftp_delete_command_threshold",
    "monitor_refresh_interval_secs",
    "monitor_visible_metrics",
    "tab_width_mode",
    "tab_standard_width",
    "tab_hover_tooltip",
    "tab_icons",
    "tab_agent_indicator",
    "profile_sort",
    "keyword_highlight",
    "custom_agents",
    "panes",
    "reconnect_enabled",
    "reconnect_max_attempts",
    "zmodem_auto_detect_enabled",
    "sudo_prompt_patterns",
    "password_feedback",
    "predictive_echo",
    "predictive_echo_threshold_ms",
    "notifications_enabled",
    "notify_command_finished",
    "notify_command_min_secs",
    "notify_terminal_requests",
    "notify_agent_waiting",
    "notify_agent_done",
    "bell_notify",
    "toast_max_visible",
    "notify_sound",
    "notify_sound_name",
    "bell_style",
];

/// The settings record that carries the notification sound file as base64,
/// beside the settings taken from the config file.
const NOTIFICATION_SOUND: &str = "notification_sound";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncSelection {
    /// Profiles, their groups, port-forwarding rules and proxy servers.
    pub profiles: bool,
    pub secrets: bool,
    pub commands: bool,
    pub known_hosts: bool,
    pub settings: bool,
    pub themes: bool,
}

impl Default for SyncSelection {
    fn default() -> Self {
        Self {
            profiles: true,
            secrets: true,
            commands: true,
            known_hosts: true,
            settings: true,
            themes: true,
        }
    }
}

impl SyncSelection {
    /// The collections this device syncs. Themes wait until the web view
    /// handed over the ones it kept, so they are not mistaken for deleted.
    pub fn categories(&self, themes_ready: bool) -> Vec<&'static str> {
        let mut categories = Vec::new();
        if self.profiles {
            categories.extend([PROFILES, PROFILE_GROUPS, TUNNELS, PROXIES]);
        }
        for (enabled, category) in [
            (self.secrets, SECRETS),
            (self.commands, COMMANDS),
            (self.commands, SERIAL_SENDS),
            (self.known_hosts, KNOWN_HOSTS),
            (self.settings, SETTINGS),
            (self.themes && themes_ready, THEMES),
        ] {
            if enabled {
                categories.push(category);
            }
        }
        categories
    }
}

/// Secrets that belong to this device's setup rather than to profiles.
pub(crate) fn is_local_secret(key: &str) -> bool {
    key.starts_with("webdav:") || key.starts_with("sync:")
}

pub(crate) fn collect(
    connection: &Connection,
    data_key: &DataKey,
    categories: &[&str],
) -> Result<Collections, String> {
    let mut collections = Collections::new();
    for &category in categories {
        let collection = match category {
            PROFILES => collect_rows(connection, "profiles", normalize_profile)?,
            TUNNELS => collect_rows(connection, "tunnels", normalize_tunnel)?,
            PROXIES => collect_rows(connection, "proxies", normalize_proxy)?,
            PROFILE_GROUPS => crate::profiles::groups::group_rows(connection)?
                .into_iter()
                .map(|(group, updated_at)| {
                    let data = profile_group_data(&group);
                    (group.id, SyncRecord::new(data, updated_at))
                })
                .collect(),
            SECRETS => collect_secrets(connection, data_key)?,
            COMMANDS => crate::command_library::repository::list_commands(connection)?
                .into_iter()
                .map(|command| Ok((command.id.clone(), command_record(&command)?)))
                .collect::<Result<_, String>>()?,
            KNOWN_HOSTS => collect_known_hosts(connection)?,
            SERIAL_SENDS => serial_sends::list_all(connection)?
                .iter()
                .map(|send| Ok((send.id.clone(), serial_send_record(send)?)))
                .collect::<Result<_, String>>()?,
            SETTINGS => collect_settings()?,
            THEMES => collect_rows(connection, "custom_themes", |value| Ok(value.clone()))?,
            other => return Err(format!("Unknown sync category '{other}'.")),
        };
        collections.insert(category.to_string(), collection);
    }
    Ok(collections)
}

fn collect_rows(
    connection: &Connection,
    table: &str,
    normalize: fn(&Value) -> Result<Value, String>,
) -> Result<Collection, String> {
    let mut statement = connection
        .prepare(&format!(
            "SELECT id, position, data, updated_at FROM {table} ORDER BY position, rowid"
        ))
        .map_err(sql_error("Failed to read sync data"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(sql_error("Failed to read sync data"))?;
    rows.into_iter()
        .map(|(id, position, data, updated_at)| {
            let mut value: Value = serde_json::from_str(&data)
                .map_err(|error| format!("Failed to parse {table} row '{id}': {error}"))?;
            if let Value::Object(fields) = &mut value {
                fields.insert(POSITION.to_string(), position.into());
            }
            Ok((id, SyncRecord::new(normalize(&value)?, updated_at)))
        })
        .collect()
}

fn collect_secrets(connection: &Connection, data_key: &DataKey) -> Result<Collection, String> {
    let mut statement = connection
        .prepare("SELECT key, updated_at FROM secrets")
        .map_err(sql_error("Failed to read saved passwords"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(sql_error("Failed to read saved passwords"))?;
    let mut collection = Collection::new();
    for (key, updated_at) in rows {
        if is_local_secret(&key) {
            continue;
        }
        if let Some(password) = get_secret(connection, data_key, &key)? {
            collection.insert(
                key,
                SyncRecord::new(Value::String(password.to_string()), Some(updated_at)),
            );
        }
    }
    Ok(collection)
}

fn known_host_id(entry: &KnownHostRecord) -> String {
    match &entry.profile_id {
        Some(id) => format!("id:{id}@{}:{}", entry.host, entry.port),
        None => format!("name:{}@{}:{}", entry.profile_name, entry.host, entry.port),
    }
}

fn known_host_data(entry: &KnownHostRecord) -> Value {
    serde_json::json!({
        "profileId": entry.profile_id,
        "profileName": entry.profile_name,
        "host": entry.host,
        "port": entry.port,
        "algorithm": entry.algorithm,
        "fingerprint": entry.fingerprint,
    })
}

fn collect_known_hosts(connection: &Connection) -> Result<Collection, String> {
    // A later row for the same endpoint wins, as it does for lookups.
    Ok(crate::ssh::store::list_known_hosts(connection)?
        .entries
        .iter()
        .map(|entry| {
            (
                known_host_id(entry),
                SyncRecord::new(known_host_data(entry), Some(entry.trusted_at)),
            )
        })
        .collect())
}

fn collect_settings() -> Result<Collection, String> {
    let config = serde_json::to_value(crate::config::load_config_file()?)
        .map_err(|error| format!("Failed to read settings: {error}"))?;
    let mut settings: Collection = SYNCED_SETTINGS
        .iter()
        .filter_map(|&key| {
            config
                .get(key)
                .map(|value| (key.to_string(), SyncRecord::new(value.clone(), None)))
        })
        .collect();
    if let Some(sound) = crate::notification::sound::export()? {
        settings.insert(
            NOTIFICATION_SOUND.to_string(),
            SyncRecord::new(Value::String(sound), None),
        );
    }
    Ok(settings)
}

/// Runs each record of `collection` through the app's model for `category`.
pub(crate) fn normalize(category: &str, collection: &Collection) -> Result<Collection, String> {
    collection
        .iter()
        .map(|(id, record)| {
            let data = match category {
                PROFILES => normalize_profile(&record.data)?,
                TUNNELS => normalize_tunnel(&record.data)?,
                PROXIES => normalize_proxy(&record.data)?,
                COMMANDS => normalize_command(id, &record.data)?,
                KNOWN_HOSTS => known_host_data(&known_host_from(record)?),
                SERIAL_SENDS => serial_send_record(&serial_send_from(id, &record.data)?)?.data,
                PROFILE_GROUPS => profile_group_data(&profile_group_from(id, &record.data)?),
                SETTINGS if id == "custom_agents" => serde_json::to_value(
                    crate::custom_agents::normalize_custom_agents(&record.data),
                )
                .map_err(|error| format!("Failed to encode custom agents: {error}"))?,
                SECRETS if record.data.is_string() => record.data.clone(),
                SECRETS => return Err(format!("Synced password '{id}' is invalid.")),
                THEMES if record.data.get("id").and_then(Value::as_str) == Some(id) => {
                    record.data.clone()
                }
                THEMES => return Err(format!("Synced theme '{id}' is invalid.")),
                _ => record.data.clone(),
            };
            Ok((id.clone(), SyncRecord::new(data, record.updated_at)))
        })
        .collect()
}

/// Splits the list position off a record's data.
fn take_position(value: &Value) -> (Value, i64) {
    let mut value = value.clone();
    let position = value
        .as_object_mut()
        .and_then(|fields| fields.remove(POSITION))
        .and_then(|position| position.as_i64())
        .unwrap_or(0);
    (value, position)
}

fn with_position(value: Value, position: i64) -> Value {
    match value {
        Value::Object(mut fields) => {
            fields.insert(POSITION.to_string(), position.into());
            Value::Object(fields)
        }
        other => other,
    }
}

fn normalize_profile(value: &Value) -> Result<Value, String> {
    let (data, position) = take_position(value);
    let profile = serde_json::from_value::<SavedProfile>(data)
        .map_err(|error| format!("Synced profile is invalid: {error}"))?;
    let encoded = crate::profiles::storage::encode_profile(&profile)?;
    let value = serde_json::from_str(&encoded)
        .map_err(|error| format!("Failed to encode profile: {error}"))?;
    Ok(with_position(value, position))
}

/// A group as synced: its fields but the id, which is the record's key.
fn profile_group_data(group: &ProfileGroup) -> Value {
    serde_json::json!({ "name": group.name, "parentId": group.parent_id })
}

/// A synced group. Older versions synced each group as `true` under its
/// name, which is the id such a group was given on upgrade.
fn profile_group_from(id: &str, data: &Value) -> Result<ProfileGroup, String> {
    if data == &Value::Bool(true) {
        return Ok(ProfileGroup {
            id: id.to_string(),
            name: id.to_string(),
            parent_id: None,
        });
    }
    let invalid = || format!("Synced profile group '{id}' is invalid.");
    let name = data
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(invalid)?;
    let parent_id = match data.get("parentId") {
        None | Some(Value::Null) => None,
        Some(Value::String(parent_id)) => Some(parent_id.clone()),
        Some(_) => return Err(invalid()),
    };
    Ok(ProfileGroup {
        id: id.to_string(),
        name: name.to_string(),
        parent_id,
    })
}

fn normalize_tunnel(value: &Value) -> Result<Value, String> {
    let (data, position) = take_position(value);
    let rule = serde_json::from_value::<TunnelRule>(data)
        .map_err(|error| format!("Synced tunnel is invalid: {error}"))?;
    let value =
        serde_json::to_value(rule).map_err(|error| format!("Failed to encode tunnel: {error}"))?;
    Ok(with_position(value, position))
}

fn normalize_proxy(value: &Value) -> Result<Value, String> {
    let (data, position) = take_position(value);
    let server = serde_json::from_value::<ProxyServer>(data)
        .map_err(|error| format!("Synced proxy is invalid: {error}"))?;
    let value =
        serde_json::to_value(server).map_err(|error| format!("Failed to encode proxy: {error}"))?;
    Ok(with_position(value, position))
}

fn command_record(command: &SavedCommand) -> Result<SyncRecord, String> {
    let mut value = serde_json::to_value(command)
        .map_err(|error| format!("Failed to encode command: {error}"))?;
    if let Value::Object(fields) = &mut value {
        for field in COMMAND_LOCAL_FIELDS {
            fields.remove(field);
        }
    }
    Ok(SyncRecord::new(value, Some(command.updated_at)))
}

/// A synced command with this device's usage counters filled in.
fn command_from(
    id: &str,
    data: &Value,
    local: Option<&SavedCommand>,
) -> Result<SavedCommand, String> {
    let mut fields = data.as_object().cloned().unwrap_or_default();
    fields.insert(
        "useCount".to_string(),
        local.map_or(0, |command| command.use_count).into(),
    );
    fields.insert(
        "lastUsedAt".to_string(),
        local.and_then(|command| command.last_used_at).into(),
    );
    fields.insert("updatedAt".to_string(), 0.into());
    let mut command = serde_json::from_value::<SavedCommand>(Value::Object(fields))
        .map_err(|error| format!("Synced command '{id}' is invalid: {error}"))?;
    command.id = id.to_string();
    Ok(command)
}

fn normalize_command(id: &str, data: &Value) -> Result<Value, String> {
    Ok(command_record(&command_from(id, data, None)?)?.data)
}

/// A send as synced: its fields but the id, which is the record's key.
fn serial_send_record(send: &SerialSend) -> Result<SyncRecord, String> {
    let mut value = serde_json::to_value(send)
        .map_err(|error| format!("Failed to encode a serial send: {error}"))?;
    if let Value::Object(fields) = &mut value {
        fields.remove("id");
    }
    Ok(SyncRecord::new(value, Some(send.sent_at)))
}

fn serial_send_from(id: &str, data: &Value) -> Result<SerialSend, String> {
    let mut fields = data.as_object().cloned().unwrap_or_default();
    fields.insert("id".to_string(), id.into());
    serde_json::from_value(Value::Object(fields))
        .map_err(|error| format!("Synced serial send '{id}' is invalid: {error}"))
}

fn known_host_from(record: &SyncRecord) -> Result<KnownHostRecord, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Synced {
        profile_id: Option<String>,
        profile_name: String,
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
    }
    let synced = serde_json::from_value::<Synced>(record.data.clone())
        .map_err(|error| format!("Synced known host is invalid: {error}"))?;
    Ok(KnownHostRecord {
        profile_id: synced.profile_id,
        profile_name: synced.profile_name,
        host: synced.host,
        port: synced.port,
        algorithm: synced.algorithm,
        fingerprint: synced.fingerprint,
        trusted_at: record.updated_at.unwrap_or(0),
    })
}

/// Ids in `local` that `merged` no longer has.
pub(crate) fn removed_ids(local: &Collection, merged: &Collection) -> Vec<String> {
    local
        .keys()
        .filter(|id| !merged.contains_key(*id))
        .cloned()
        .collect()
}

/// Records of `merged` that are new or differ from `local`.
fn changed<'a>(
    local: &'a Collection,
    merged: &'a Collection,
) -> impl Iterator<Item = (&'a String, &'a SyncRecord)> {
    merged
        .iter()
        .filter(|(id, record)| local.get(*id).is_none_or(|old| old.data != record.data))
}

/// Writes the database categories of `merged` (normalized) over `local`.
pub(crate) fn apply_database(
    transaction: &Transaction<'_>,
    data_key: &DataKey,
    category: &str,
    local: &Collection,
    merged: &Collection,
) -> Result<(), String> {
    let removed = removed_ids(local, merged);
    match category {
        PROFILES => {
            crate::profiles::storage::delete_profiles(transaction, &removed)?;
            for (id, record) in changed(local, merged) {
                let (data, position) = take_position(&record.data);
                let mut profile = serde_json::from_value::<SavedProfile>(data)
                    .map_err(|error| format!("Synced profile is invalid: {error}"))?;
                profile.id = id.clone();
                upsert_row(
                    transaction,
                    "profiles",
                    id,
                    position,
                    &crate::profiles::storage::encode_profile(&profile)?,
                )?;
            }
        }
        TUNNELS => {
            for id in &removed {
                crate::tunnel::storage::delete_tunnel(transaction, id)?;
            }
            for (id, record) in changed(local, merged) {
                let (data, position) = take_position(&record.data);
                let mut rule = serde_json::from_value::<TunnelRule>(data)
                    .map_err(|error| format!("Synced tunnel is invalid: {error}"))?;
                rule.id = id.clone();
                let encoded = serde_json::to_string(&rule)
                    .map_err(|error| format!("Failed to encode tunnel: {error}"))?;
                upsert_row(transaction, "tunnels", id, position, &encoded)?;
            }
        }
        PROXIES => {
            for id in &removed {
                crate::proxy::storage::delete_proxy(transaction, id)?;
            }
            for (id, record) in changed(local, merged) {
                let (data, position) = take_position(&record.data);
                let mut server = serde_json::from_value::<ProxyServer>(data)
                    .map_err(|error| format!("Synced proxy is invalid: {error}"))?;
                server.id = id.clone();
                crate::proxy::storage::put_proxy_at(transaction, &server, position)?;
            }
        }
        PROFILE_GROUPS => {
            for id in &removed {
                crate::profiles::groups::delete_group_row(transaction, id)?;
            }
            for (id, record) in changed(local, merged) {
                crate::profiles::groups::put_group(
                    transaction,
                    &profile_group_from(id, &record.data)?,
                )?;
            }
        }
        COMMANDS => {
            let current = crate::command_library::repository::list_commands(transaction)?;
            for id in &removed {
                crate::command_library::repository::delete_command(transaction, id)?;
            }
            for (id, record) in changed(local, merged) {
                let existing = current.iter().find(|command| &command.id == id);
                let mut command = command_from(id, &record.data, existing)?;
                command.updated_at = record
                    .updated_at
                    .unwrap_or_else(|| chrono::Utc::now().timestamp_millis());
                crate::command_library::repository::save_command(transaction, &command)?;
            }
        }
        SERIAL_SENDS => {
            serial_sends::delete(transaction, &removed)?;
            for (id, record) in changed(local, merged) {
                serial_sends::put(transaction, &serial_send_from(id, &record.data)?)?;
            }
            // Two devices' sends together can run past the limit.
            serial_sends::trim(transaction)?;
        }
        KNOWN_HOSTS => {
            let entries = merged
                .values()
                .map(known_host_from)
                .collect::<Result<Vec<_>, _>>()?;
            crate::ssh::store::replace_known_hosts(transaction, &KnownHostStore { entries })?;
        }
        THEMES => {
            for id in &removed {
                crate::themes::delete_theme(transaction, id)?;
            }
            for (_, record) in changed(local, merged) {
                let (theme, position) = take_position(&record.data);
                crate::themes::upsert_theme(transaction, &theme, position)?;
            }
        }
        SECRETS => {
            for key in removed.iter().filter(|key| !is_local_secret(key)) {
                delete_secret(transaction, key)?;
            }
            for (key, record) in changed(local, merged) {
                if is_local_secret(key) {
                    continue;
                }
                let password = record.data.as_str().unwrap_or_default();
                put_secret(transaction, data_key, key, password)?;
            }
        }
        other => return Err(format!("'{other}' is not stored in the database.")),
    }
    Ok(())
}

fn upsert_row(
    connection: &Connection,
    table: &str,
    id: &str,
    position: i64,
    data: &str,
) -> Result<(), String> {
    connection
        .execute(
            &format!(
                "INSERT INTO {table} (id, position, data) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(id) DO UPDATE SET position = excluded.position, data = excluded.data"
            ),
            params![id, position, data],
        )
        .map_err(sql_error("Failed to save synced data"))?;
    Ok(())
}

/// Writes synced settings over the current ones.
pub(crate) fn apply_settings(merged: &Collection) -> Result<(), String> {
    let mut config = serde_json::to_value(crate::config::load_config_file()?)
        .map_err(|error| format!("Failed to read settings: {error}"))?;
    let Value::Object(fields) = &mut config else {
        return Err("Settings are not an object.".to_string());
    };
    for (key, record) in merged {
        if SYNCED_SETTINGS.contains(&key.as_str()) {
            fields.insert(key.clone(), record.data.clone());
        } else if key == NOTIFICATION_SOUND {
            let sound = record
                .data
                .as_str()
                .ok_or("The synced notification sound is invalid.")?;
            crate::notification::sound::restore(sound)?;
        }
    }
    let config = serde_json::from_value::<AppConfig>(config)
        .map_err(|error| format!("Synced settings are invalid: {error}"))?;
    crate::config::save_config_file(&config)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::SETTINGS;
    use super::SYNCED_SETTINGS;
    use super::normalize;
    use crate::config::AppConfig;
    use crate::custom_agents::CustomAgent;
    use crate::sync::merge::Collection;
    use crate::sync::merge::SyncRecord;
    use crate::sync::merge::merge_collection;

    fn custom_agent(id: &str, name: &str) -> serde_json::Value {
        json!({
            "id": id,
            "displayName": name,
            "executables": [id],
            "resumeArgv": [id, "--resume", "{session}"]
        })
    }

    #[test]
    fn every_synced_setting_names_a_config_field() {
        let config = serde_json::to_value(AppConfig::default()).unwrap();
        for key in SYNCED_SETTINGS {
            assert!(config.get(key).is_some(), "{key} is not a config field");
        }
        assert!(SYNCED_SETTINGS.contains(&"tab_icons"));
        assert!(SYNCED_SETTINGS.contains(&"tab_agent_indicator"));
        assert!(SYNCED_SETTINGS.contains(&"custom_agents"));
    }

    #[test]
    fn custom_agents_collect_normalize_and_apply_round_trip() {
        let mut config = AppConfig::default();
        let agent: CustomAgent =
            serde_json::from_value(custom_agent("my-agent", "My Agent")).expect("valid agent");
        config.custom_agents.insert("my-agent".to_string(), agent);
        let collected = serde_json::to_value(&config).unwrap()["custom_agents"].clone();
        let collection = Collection::from([(
            "custom_agents".to_string(),
            SyncRecord::new(collected, None),
        )]);

        let normalized = normalize(SETTINGS, &collection).expect("normalize settings");

        let mut fields = serde_json::to_value(AppConfig::default()).unwrap();
        fields["custom_agents"] = normalized["custom_agents"].data.clone();
        let applied: AppConfig = serde_json::from_value(fields).expect("apply settings");
        assert_eq!(applied.custom_agents, config.custom_agents);
    }

    #[test]
    fn corrupt_remote_custom_agents_normalize_to_an_empty_map() {
        let collection = Collection::from([(
            "custom_agents".to_string(),
            SyncRecord::new(
                json!({
                    "bad": {"id": "bad id", "displayName": ""},
                    "mismatch": {"id": "other", "displayName": "Other"},
                    "claude": {"id": "claude", "displayName": "Claude"}
                }),
                None,
            ),
        )]);

        let normalized = normalize(SETTINGS, &collection).expect("normalize settings");

        assert_eq!(normalized["custom_agents"].data, json!({}));
    }

    #[test]
    fn concurrent_custom_agent_additions_merge_both_devices() {
        let base = Collection::from([(
            "custom_agents".to_string(),
            SyncRecord::new(json!({}), None),
        )]);
        let local = Collection::from([(
            "custom_agents".to_string(),
            SyncRecord::new(
                json!({"agent-a": custom_agent("agent-a", "Agent A")}),
                Some(1),
            ),
        )]);
        let remote = Collection::from([(
            "custom_agents".to_string(),
            SyncRecord::new(
                json!({"agent-b": custom_agent("agent-b", "Agent B")}),
                Some(2),
            ),
        )]);

        let outcome = merge_collection(Some(&base), &local, &remote);
        assert_eq!(outcome.conflicts, ["custom_agents"]);
        let normalized = normalize(SETTINGS, &outcome.merged).expect("normalize merged");
        let agents: BTreeMap<String, CustomAgent> =
            serde_json::from_value(normalized["custom_agents"].data.clone()).expect("agents");
        assert_eq!(
            agents.keys().map(String::as_str).collect::<Vec<_>>(),
            ["agent-a", "agent-b"]
        );
    }
}
