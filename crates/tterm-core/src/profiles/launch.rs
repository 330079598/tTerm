//! Display-safe saved profiles and launches for the native picker.
//!
//! Browsing reads only profile metadata. Secrets are resolved later by the
//! existing session authentication path when a confirmed tab starts.

use crate::connections::profile_connections::build_connection_from_profile;
use crate::core::session::types::PtyConnectionOptions;
use crate::db::sql_error;
use crate::distro::DistroId;
use crate::profiles::connection::connection_options_for_profile;
use crate::profiles::groups::{group_paths, list_groups};
use crate::profiles::storage::{find_profile, normalize_profile};
use crate::profiles::types::SavedProfile;
use crate::serial::settings::{normalize_serial_settings, serial_summary};
use crate::workspace::tab::Tab;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

/// The metadata shown for a saved SSH profile before it is opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSshProfileSummary {
    pub id: String,
    pub name: String,
    pub username: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// The names of the group and the groups above it, from the top, joined
    /// by ` / `; `None` when the profile is ungrouped or its group is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_path: Option<String>,
    /// How the profile signs in: `key`, `agent`, `interactive` or `password`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    /// Whether the saved jump-host chain is used; `None` for a profile from
    /// before the chain could be switched off, which uses it when it has hops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_jump_host: Option<bool>,
    /// The hop hosts in order, so the picker can say `via <host>` or
    /// `via <count> jumps` without loading the chain's saved secrets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jump_hosts: Vec<String>,
}

impl SavedSshProfileSummary {
    /// The `user@host:port` label shown in the picker, without secrets.
    pub fn endpoint(&self) -> String {
        ssh_endpoint(self.username.as_deref(), self.host.as_deref(), self.port)
    }
}

/// The `user@host:port` label of an SSH target, without secrets.
fn ssh_endpoint(username: Option<&str>, host: Option<&str>, port: Option<u16>) -> String {
    let mut endpoint = String::new();
    if let Some(username) = username.filter(|username| !username.trim().is_empty()) {
        endpoint.push_str(username);
        endpoint.push('@');
    }
    let host = host
        .filter(|host| !host.trim().is_empty())
        .unwrap_or("not configured");
    if host.contains(':') && !host.starts_with('[') {
        endpoint.push('[');
        endpoint.push_str(host);
        endpoint.push(']');
    } else {
        endpoint.push_str(host);
    }
    if let Some(port) = port {
        endpoint.push(':');
        endpoint.push_str(&port.to_string());
    }
    endpoint
}

/// One saved SSH host with the group id needed for MCP grant inheritance.
///
/// The record carries display metadata only and never loads or projects
/// passwords, key passphrases or sudo secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpHostRecord {
    /// The safe outward summary of the saved host.
    pub summary: SavedSshProfileSummary,
    /// The id of the group the host is filed in, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// A confirmed saved profile together with the tab and connection to open.
#[derive(Debug, Clone)]
pub struct SavedSshLaunch {
    pub summary: SavedSshProfileSummary,
    pub connection: PtyConnectionOptions,
    /// The saved tab fields; its id is assigned by the window.
    pub saved_tab: Tab,
}

/// Why a saved SSH profile could not become a launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedSshLaunchError {
    /// The exact saved id no longer exists.
    NotFound,
    /// The exact saved id names a connection that is not SSH.
    NotSsh,
    /// The saved profile could not be read or prepared for a connection.
    Unavailable(String),
}

/// Reads the safe metadata of every saved SSH profile.
///
/// This only reads the isolated profile database: it does not touch the
/// keychain, resolve secrets, or open a network connection.
pub fn load_saved_ssh_profile_summaries() -> Result<Vec<SavedSshProfileSummary>, String> {
    crate::db::read(list_saved_ssh_profile_summaries)
}

/// Reads every saved SSH host with its group id for MCP policy evaluation.
///
/// This mirrors the safe summary projection and never selects credentials.
pub fn load_mcp_host_records() -> Result<Vec<McpHostRecord>, String> {
    crate::db::read(list_mcp_host_records)
}

/// Projects only the display fields of SSH profiles, in their saved order.
///
/// The query keeps the rest of each JSON document, including secrets and
/// connection options, out of memory. Non-SSH records are filtered in SQL so a
/// malformed or future record type cannot break browsing.
pub fn list_saved_ssh_profile_summaries(
    connection: &Connection,
) -> Result<Vec<SavedSshProfileSummary>, String> {
    ssh_profile_rows(connection).map(|rows| rows.into_iter().map(|(summary, _)| summary).collect())
}

/// Projects every SSH host together with its group id for MCP policy.
pub fn list_mcp_host_records(connection: &Connection) -> Result<Vec<McpHostRecord>, String> {
    ssh_profile_rows(connection).map(|rows| {
        rows.into_iter()
            .map(|(summary, group_id)| McpHostRecord { summary, group_id })
            .collect()
    })
}

fn ssh_profile_rows(
    connection: &Connection,
) -> Result<Vec<(SavedSshProfileSummary, Option<String>)>, String> {
    let paths = group_paths(&list_groups(connection)?);
    let mut statement = connection
        .prepare(
            "SELECT id, \
                    COALESCE(json_extract(data, '$.name'), id), \
                    json_extract(data, '$.username'), \
                    json_extract(data, '$.host'), \
                    json_extract(data, '$.port'), \
                    COALESCE(json_extract(data, '$.group_id'), json_extract(data, '$.group')), \
                    json_extract(data, '$.auth_method'), \
                    json_extract(data, '$.use_jump_host'), \
                    json_extract(data, '$.jump_hosts') \
             FROM profiles \
             WHERE json_extract(data, '$.connection_type') = 'ssh' \
             ORDER BY position, rowid",
        )
        .map_err(sql_error("Failed to read saved SSH profiles"))?;
    let rows = statement
        .query_map([], |row| {
            let port = row
                .get::<_, Option<i64>>(4)?
                .and_then(|port| u16::try_from(port).ok());
            let group_id = row
                .get::<_, Option<String>>(5)?
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty());
            let group_path = group_id.as_deref().and_then(|id| paths.get(id).cloned());
            Ok((
                SavedSshProfileSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    username: row.get(2)?,
                    host: row.get(3)?,
                    port,
                    group_path,
                    auth_method: row.get(6)?,
                    use_jump_host: stored_bool(row.get(7)?),
                    jump_hosts: jump_host_labels(row.get(8)?),
                },
                group_id,
            ))
        })
        .map_err(sql_error("Failed to read saved SSH profiles"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(sql_error("Failed to read saved SSH profiles"))
}

/// Builds the launch for one exact saved profile id.
///
/// There is deliberately no name fallback here. A caller that already knows
/// a profile id must never open a different profile after a rename or delete.
pub fn load_saved_ssh_launch(profile_id: &str) -> Result<SavedSshLaunch, SavedSshLaunchError> {
    launch_from_lookup(profile_id, find_profile(profile_id))
}

/// Keeps SSH profiles in their saved order and maps only display-safe fields.
pub fn summarize_profiles(profiles: &[SavedProfile]) -> Vec<SavedSshProfileSummary> {
    profiles
        .iter()
        .filter(|profile| profile.connection_type == "ssh")
        .map(summarize_profile)
        .collect()
}

/// Builds a launch from a profile that was already read from storage.
pub fn launch_from_saved_profile(
    profile: &SavedProfile,
) -> Result<SavedSshLaunch, SavedSshLaunchError> {
    if profile.connection_type != "ssh" {
        return Err(SavedSshLaunchError::NotSsh);
    }
    let mut normalized = profile.clone();
    normalize_profile(&mut normalized);
    let connection =
        connection_options_for_profile(&normalized).map_err(SavedSshLaunchError::Unavailable)?;
    Ok(SavedSshLaunch {
        summary: summarize_profile(&normalized),
        connection,
        saved_tab: build_connection_from_profile(&normalized),
    })
}

fn summarize_profile(profile: &SavedProfile) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: profile.id.clone(),
        name: profile.name.clone(),
        username: profile.username.clone(),
        host: profile.host.clone(),
        port: profile.port,
        group_path: profile.group_path.clone(),
        auth_method: profile.auth_method.clone(),
        use_jump_host: profile.use_jump_host,
        jump_hosts: profile
            .jump_hosts
            .iter()
            .map(|hop| hop.host.clone())
            .filter(|host| !host.trim().is_empty())
            .collect(),
    }
}

/// Reads a stored JSON boolean, which SQLite hands back as `0` or `1`.
fn stored_bool(raw: Option<rusqlite::types::Value>) -> Option<bool> {
    match raw? {
        rusqlite::types::Value::Integer(number) => Some(number != 0),
        rusqlite::types::Value::Real(number) => Some(number != 0.0),
        rusqlite::types::Value::Text(text) => match text.trim() {
            "1" | "true" => Some(true),
            "0" | "false" => Some(false),
            _ => None,
        },
        rusqlite::types::Value::Null | rusqlite::types::Value::Blob(_) => None,
    }
}

/// The hop hosts of a stored jump-host chain, in order and without blanks.
///
/// Anything but a JSON array of objects with a host contributes no hop, so a
/// damaged record still lists instead of failing the whole picker.
fn jump_host_labels(raw: Option<String>) -> Vec<String> {
    raw.as_deref()
        .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(raw).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|hop| hop.get("host").and_then(serde_json::Value::as_str))
        .filter(|host| !host.trim().is_empty())
        .map(str::to_string)
        .collect()
}

fn launch_from_lookup(
    profile_id: &str,
    lookup: Result<Option<SavedProfile>, String>,
) -> Result<SavedSshLaunch, SavedSshLaunchError> {
    match lookup {
        Ok(Some(profile)) if profile.id == profile_id => launch_from_saved_profile(&profile),
        Ok(Some(_)) | Ok(None) => Err(SavedSshLaunchError::NotFound),
        Err(error) => Err(SavedSshLaunchError::Unavailable(error)),
    }
}

/// The metadata shown for a saved connection before it is opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedProfileSummary {
    pub id: String,
    pub name: String,
    /// `ssh` or `serial`; other profile kinds never reach the picker.
    pub connection_type: String,
    /// The SSH host's last recognized distribution, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro: Option<DistroId>,
    pub username: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// The names of the group and the groups above it, from the top, joined
    /// by ` / `; `None` when the profile is ungrouped or its group is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_path: Option<String>,
    /// How the profile signs in: `key`, `agent`, `interactive` or `password`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    /// Whether the saved jump-host chain is used; `None` for a profile from
    /// before the chain could be switched off, which uses it when it has hops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_jump_host: Option<bool>,
    /// The hop hosts in order, so the picker can say `via <host>` or
    /// `via <count> jumps` without loading the chain's saved secrets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jump_hosts: Vec<String>,
    /// A serial profile's port, trimmed; `None` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial_port: Option<String>,
    /// A serial profile's framing, such as `115200 8N1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial_summary: Option<String>,
}

impl SavedProfileSummary {
    /// A local connection has no remote address or serial framing.
    pub fn is_local(&self) -> bool {
        self.connection_type == "terminal"
    }

    /// Whether the profile opens a serial port instead of an SSH session.
    pub fn is_serial(&self) -> bool {
        self.connection_type == "serial"
    }

    /// The label shown in the picker, without secrets.
    pub fn endpoint(&self) -> String {
        if self.is_local() {
            return "Local terminal".to_owned();
        }
        if self.is_serial() {
            return self
                .serial_port
                .as_deref()
                .map(str::trim)
                .filter(|port| !port.is_empty())
                .unwrap_or("not configured")
                .to_string();
        }
        ssh_endpoint(self.username.as_deref(), self.host.as_deref(), self.port)
    }
}

impl From<SavedSshProfileSummary> for SavedProfileSummary {
    fn from(summary: SavedSshProfileSummary) -> Self {
        Self {
            id: summary.id,
            name: summary.name,
            connection_type: "ssh".to_string(),
            distro: None,
            username: summary.username,
            host: summary.host,
            port: summary.port,
            group_path: summary.group_path,
            auth_method: summary.auth_method,
            use_jump_host: summary.use_jump_host,
            jump_hosts: summary.jump_hosts,
            serial_port: None,
            serial_summary: None,
        }
    }
}

/// A confirmed saved profile together with the tab and connection to open.
#[derive(Debug, Clone)]
pub struct SavedProfileLaunch {
    pub summary: SavedProfileSummary,
    pub connection: PtyConnectionOptions,
    /// The saved tab fields; its id is assigned by the window.
    pub saved_tab: Tab,
}

impl From<SavedSshLaunch> for SavedProfileLaunch {
    fn from(launch: SavedSshLaunch) -> Self {
        Self {
            summary: SavedProfileSummary {
                distro: launch
                    .saved_tab
                    .distro_id
                    .as_deref()
                    .and_then(DistroId::from_str),
                ..launch.summary.into()
            },
            connection: launch.connection,
            saved_tab: launch.saved_tab,
        }
    }
}

/// Why a saved profile could not become a launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedProfileLaunchError {
    /// The exact saved id no longer exists.
    NotFound,
    /// The exact saved id names a connection that is neither SSH nor serial.
    UnsupportedType,
    /// The saved profile could not be read or prepared for a connection.
    Unavailable(String),
}

/// Reads the safe metadata of every supported profile.
///
/// This only reads the isolated profile database: it does not touch the
/// keychain, resolve secrets, or open a network connection.
pub fn load_saved_profile_summaries() -> Result<Vec<SavedProfileSummary>, String> {
    crate::db::read(list_saved_profile_summaries)
}

/// Projects only the display fields of supported profiles, in their
/// saved order.
///
/// The query keeps the rest of each JSON document, including secrets and
/// connection options, out of memory. Other record types are filtered in SQL
/// so a malformed or future record type cannot break browsing.
pub fn list_saved_profile_summaries(
    connection: &Connection,
) -> Result<Vec<SavedProfileSummary>, String> {
    let paths = group_paths(&list_groups(connection)?);
    let mut statement = connection
        .prepare(
            "SELECT id, \
                    COALESCE(json_extract(data, '$.name'), id), \
                    json_extract(data, '$.connection_type'), \
                    json_extract(data, '$.username'), \
                    json_extract(data, '$.host'), \
                    json_extract(data, '$.port'), \
                    COALESCE(json_extract(data, '$.group_id'), json_extract(data, '$.group')), \
                    json_extract(data, '$.auth_method'), \
                    json_extract(data, '$.use_jump_host'), \
                    json_extract(data, '$.jump_hosts'), \
                    json_extract(data, '$.serial'), \
                    json_extract(data, '$.distro') \
             FROM profiles \
             WHERE json_extract(data, '$.connection_type') IN ('ssh', 'serial', 'terminal') \
             ORDER BY position, rowid",
        )
        .map_err(sql_error("Failed to read saved connection profiles"))?;
    let rows = statement
        .query_map([], |row| {
            let connection_type: String = row.get(2)?;
            let (serial_port, serial_summary, distro) = if connection_type == "serial" {
                let (port, framing) = stored_serial_fields(row.get(10)?);
                (port, framing, None)
            } else {
                let distro = row.get_ref(11)?.as_str().ok().and_then(DistroId::from_str);
                (None, None, distro)
            };
            let group_path = row
                .get::<_, Option<String>>(6)?
                .and_then(|id| paths.get(id.trim()).cloned());
            Ok(SavedProfileSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                connection_type,
                distro,
                username: row.get(3)?,
                host: row.get(4)?,
                port: row
                    .get::<_, Option<i64>>(5)?
                    .and_then(|port| u16::try_from(port).ok()),
                group_path,
                auth_method: row.get(7)?,
                use_jump_host: stored_bool(row.get(8)?),
                jump_hosts: jump_host_labels(row.get(9)?),
                serial_port,
                serial_summary,
            })
        })
        .map_err(sql_error("Failed to read saved connection profiles"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(sql_error("Failed to read saved connection profiles"))
}

/// Keeps SSH, local and serial profiles in their saved order and maps only
/// display-safe fields.
pub fn summarize_saved_profiles(profiles: &[SavedProfile]) -> Vec<SavedProfileSummary> {
    profiles
        .iter()
        .filter(|profile| {
            matches!(
                profile.connection_type.as_str(),
                "ssh" | "serial" | "terminal"
            )
        })
        .map(summarize_connection_profile)
        .collect()
}

/// Builds the launch for one exact saved profile id.
///
/// There is deliberately no name fallback here. A caller that already knows
/// a profile id must never open a different profile after a rename or delete.
pub fn load_saved_profile_launch(
    profile_id: &str,
) -> Result<SavedProfileLaunch, SavedProfileLaunchError> {
    launch_profile_from_lookup(profile_id, find_profile(profile_id))
}

/// Builds a launch from a profile that was already read from storage.
///
/// Only SSH, local and serial profiles open a tab; every other connection type is
/// rejected instead of being guessed at.
pub fn launch_from_saved_connection_profile(
    profile: &SavedProfile,
) -> Result<SavedProfileLaunch, SavedProfileLaunchError> {
    match profile.connection_type.as_str() {
        "ssh" | "serial" | "terminal" => {}
        _ => return Err(SavedProfileLaunchError::UnsupportedType),
    }
    let mut normalized = profile.clone();
    normalize_profile(&mut normalized);
    let connection = if normalized.connection_type == "terminal" {
        super::connection::local_connection_options(&normalized)
    } else {
        connection_options_for_profile(&normalized)
    }
    .map_err(SavedProfileLaunchError::Unavailable)?;
    Ok(SavedProfileLaunch {
        summary: summarize_connection_profile(&normalized),
        connection,
        saved_tab: build_connection_from_profile(&normalized),
    })
}

fn launch_profile_from_lookup(
    profile_id: &str,
    lookup: Result<Option<SavedProfile>, String>,
) -> Result<SavedProfileLaunch, SavedProfileLaunchError> {
    match lookup {
        Ok(Some(profile)) if profile.id == profile_id => {
            launch_from_saved_connection_profile(&profile)
        }
        Ok(Some(_)) | Ok(None) => Err(SavedProfileLaunchError::NotFound),
        Err(error) => Err(SavedProfileLaunchError::Unavailable(error)),
    }
}

fn summarize_connection_profile(profile: &SavedProfile) -> SavedProfileSummary {
    let mut summary = SavedProfileSummary::from(summarize_profile(profile));
    summary.connection_type = profile.connection_type.clone();
    if summary.is_serial() {
        let raw = serde_json::to_value(&profile.serial).unwrap_or(serde_json::Value::Null);
        (summary.serial_port, summary.serial_summary) = serial_fields(&raw);
    } else {
        summary.distro = profile.distro.as_deref().and_then(DistroId::from_str);
    }
    summary
}

/// The port and framing of a stored serial record.
///
/// Settings a port cannot open fall back to their defaults, so a damaged
/// record still lists instead of failing the whole picker.
fn stored_serial_fields(raw: Option<String>) -> (Option<String>, Option<String>) {
    let raw = raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .unwrap_or(serde_json::Value::Null);
    serial_fields(&raw)
}

fn serial_fields(raw: &serde_json::Value) -> (Option<String>, Option<String>) {
    let settings = normalize_serial_settings(raw);
    let port = settings.port.trim().to_string();
    (
        (!port.is_empty()).then_some(port),
        Some(serial_summary(&settings)),
    )
}

#[cfg(test)]
mod tests;
