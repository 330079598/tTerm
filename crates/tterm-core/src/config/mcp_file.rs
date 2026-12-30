//! Local-only MCP settings and grants.
//!
//! MCP policy lives in its own files rather than in `config.json` or a host
//! profile, so it stays on this device: sync and backup copy known settings
//! and databases, never these files. Both files are security-sensitive local
//! policy, so they are written atomically with owner-only permissions.
//!
//! A missing file means the defaults (MCP off and every host hidden). A
//! damaged file is reported with the path to repair and is never replaced
//! with defaults by a save.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::atomic::atomic_write_private;
use super::paths::ensure_config_dir;
use crate::mcp::McpAccessLevel;

/// The MCP settings file in the config directory.
pub const MCP_SETTINGS_FILE: &str = "mcp.json";
/// The MCP grants file in the config directory.
pub const MCP_GRANTS_FILE: &str = "mcp-grants.json";
/// The default port for the optional remote-access listener.
pub const DEFAULT_REMOTE_PORT: u16 = 3847;

/// One top-level file field, kept as raw JSON so a value this version does
/// not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// Where the MCP settings file lives under `config_dir`.
pub fn mcp_settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join(MCP_SETTINGS_FILE)
}

/// Where the MCP grants file lives under `config_dir`.
pub fn mcp_grants_path(config_dir: &Path) -> PathBuf {
    config_dir.join(MCP_GRANTS_FILE)
}

/// The MCP policy settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpSettings {
    /// Master switch; off after a fresh install and after an upgrade.
    pub enabled: bool,
    /// Whether the user accepted the one-time AI-access risk explanation.
    pub risk_acknowledged: bool,
    /// Access level a host inherits when it and its groups set none.
    pub default_access: McpAccessLevel,
    /// Highest level any host, group or bridge narrowing may reach.
    pub access_ceiling: McpAccessLevel,
    /// Expose host addresses and usernames in host summaries.
    pub expose_addresses: bool,
    /// Let MCP see and read local tabs; off by default.
    pub local_sessions_visible: bool,
    /// Seconds an approval request waits before it is denied.
    pub approval_timeout_secs: u32,
    /// Let a bridge client launch a connection; off by default.
    pub allow_launch_from_bridge: bool,
    /// Optional remote-access listener, off by default.
    pub remote_access: McpRemoteAccess,
    /// Whole capability domains that can be disabled globally.
    pub capabilities: McpCapabilities,
    /// Resource and concurrency bounds.
    pub limits: McpLimits,
    /// Audit record retention and output storage.
    pub audit: McpAuditSettings,
    /// Saved-command ids the user marked available to MCP on this computer.
    pub mcp_enabled_snippets: Vec<String>,
    /// Local directories MCP SFTP download/upload tools may access; empty denies all transfers.
    pub allowed_local_paths: Vec<String>,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            risk_acknowledged: false,
            default_access: McpAccessLevel::Hidden,
            access_ceiling: McpAccessLevel::Trusted,
            expose_addresses: true,
            local_sessions_visible: false,
            approval_timeout_secs: 120,
            allow_launch_from_bridge: false,
            remote_access: McpRemoteAccess::default(),
            capabilities: McpCapabilities::default(),
            limits: McpLimits::default(),
            audit: McpAuditSettings::default(),
            mcp_enabled_snippets: Vec::new(),
            allowed_local_paths: Vec::new(),
        }
    }
}

/// The optional remote-access listener settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpRemoteAccess {
    /// Remote access is off by default.
    pub enabled: bool,
    /// Listener port; consumers validate it within `1024..=65535`.
    pub port: u16,
    /// Whether the user accepted the remote-access risk explanation.
    pub risk_acknowledged: bool,
    /// Transport mode; `sshTunnel` is the default when it is enabled.
    pub mode: String,
    /// Address the LAN listener binds when it is enabled.
    pub bind_address: String,
    /// Source networks allowed to reach the LAN listener.
    pub allowed_cidrs: Vec<String>,
    /// Whether the LAN listener requires TLS.
    pub https: bool,
    /// Pinned leaf certificate SHA-256 fingerprint confirmed by the user.
    pub pinned_cert_fingerprint: Option<String>,
}

impl Default for McpRemoteAccess {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_REMOTE_PORT,
            risk_acknowledged: false,
            mode: "sshTunnel".to_string(),
            bind_address: String::new(),
            allowed_cidrs: Vec::new(),
            https: true,
            pinned_cert_fingerprint: None,
        }
    }
}

/// Whole capability domains that can be disabled globally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpCapabilities {
    /// Remote command execution.
    pub exec: bool,
    /// SFTP reads and writes.
    pub sftp: bool,
    /// Listing and reading sessions.
    pub sessions: bool,
    /// Tunnel listing and management.
    pub tunnels: bool,
    /// Tools that only hand work to the user interface.
    pub ui_handoff: bool,
    /// MCP-driven privilege elevation; off by default.
    pub sudo: bool,
}

impl Default for McpCapabilities {
    fn default() -> Self {
        Self {
            exec: true,
            sftp: true,
            sessions: true,
            tunnels: true,
            ui_handoff: true,
            sudo: false,
        }
    }
}

/// Default per-host cap on concurrent MCP remote commands.
pub const DEFAULT_MAX_CONCURRENT_PER_HOST: u32 = 4;

/// Resource and concurrency bounds for MCP clients and calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpLimits {
    /// Maximum connected clients at once.
    pub max_clients: u32,
    /// Maximum in-flight calls per client.
    pub max_concurrent_calls_per_client: u32,
    /// Maximum calls per minute across all clients.
    pub max_calls_per_minute: u32,
    /// Maximum output bytes returned or collected for one call.
    pub max_output_bytes: u64,
    /// Maximum concurrent MCP remote commands on one host.
    #[serde(default = "default_max_concurrent_per_host")]
    pub max_concurrent_per_host: u32,
}

fn default_max_concurrent_per_host() -> u32 {
    DEFAULT_MAX_CONCURRENT_PER_HOST
}

impl Default for McpLimits {
    fn default() -> Self {
        Self {
            max_clients: 8,
            max_concurrent_calls_per_client: 4,
            max_calls_per_minute: 120,
            max_output_bytes: 1_048_576,
            max_concurrent_per_host: DEFAULT_MAX_CONCURRENT_PER_HOST,
        }
    }
}

/// Audit record retention and captured output prefix settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpAuditSettings {
    /// Days audit records are kept; 0 disables cleanup.
    pub retention_days: u32,
    /// Bytes of each call's output stored as a prefix in the audit record.
    pub store_output_prefix_bytes: u64,
}

impl Default for McpAuditSettings {
    fn default() -> Self {
        Self {
            retention_days: 30,
            store_output_prefix_bytes: 0,
        }
    }
}

/// Local MCP grants keyed by host and profile group id.
///
/// Only ids the user granted are stored here, never in `SavedProfile`, so a
/// grant cannot travel with synced or backed-up profiles. Ids this version
/// does not know are kept on save and ignored when policy is evaluated.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct McpGrants {
    /// Explicit access level per profile group id.
    pub groups: BTreeMap<String, McpAccessLevel>,
    /// Explicit access level per host profile id.
    pub hosts: BTreeMap<String, McpAccessLevel>,
    /// Group ids that enforce the production upper bound.
    pub protected_groups: Vec<String>,
    /// Host ids that enforce the production upper bound.
    pub protected_hosts: Vec<String>,
    /// Host ids for which the user allowed MCP elevation.
    pub sudo_hosts: Vec<String>,
}

/// Loads the MCP settings from the configured config directory.
pub fn load_mcp_settings() -> Result<McpSettings, String> {
    load_mcp_settings_in(&ensure_config_dir()?)
}

/// Saves the MCP settings to the configured config directory.
pub fn save_mcp_settings(settings: &McpSettings) -> Result<(), String> {
    save_mcp_settings_in(&ensure_config_dir()?, settings)
}

/// Loads the MCP settings under `config_dir`; a missing file returns defaults.
pub fn load_mcp_settings_in(config_dir: &Path) -> Result<McpSettings, String> {
    load_json_in(&mcp_settings_path(config_dir), "MCP settings")
}

/// Saves the MCP settings under `config_dir`, refusing to overwrite a damaged
/// file with defaults.
pub fn save_mcp_settings_in(config_dir: &Path, settings: &McpSettings) -> Result<(), String> {
    write_private_json(
        &mcp_settings_path(config_dir),
        settings,
        "MCP settings",
        |raw| parse_object_json::<McpSettings>(raw).map(|_| ()),
    )
}

/// Marks or unmarks one saved command as available to MCP in the local file.
pub fn set_mcp_snippet_enabled(id: &str, enabled: bool) -> Result<(), String> {
    set_mcp_snippet_enabled_in(&ensure_config_dir()?, id, enabled)
}

/// Marks or unmarks one saved command under `config_dir`, preserving every
/// other settings field and every unknown top-level field in the file.
pub fn set_mcp_snippet_enabled_in(
    config_dir: &Path,
    id: &str,
    enabled: bool,
) -> Result<(), String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("A snippet id must not be empty.".to_string());
    }
    let mut settings = load_mcp_settings_in(config_dir)?;
    let already_enabled = settings.mcp_enabled_snippets.iter().any(|item| item == id);
    if enabled {
        if !already_enabled {
            settings.mcp_enabled_snippets.push(id.to_string());
        }
    } else {
        settings.mcp_enabled_snippets.retain(|item| item != id);
    }
    save_mcp_settings_in(config_dir, &settings)
}

/// Loads the MCP grants from the configured config directory.
pub fn load_mcp_grants() -> Result<McpGrants, String> {
    load_mcp_grants_in(&ensure_config_dir()?)
}

/// Saves the MCP grants to the configured config directory.
pub fn save_mcp_grants(grants: &McpGrants) -> Result<(), String> {
    save_mcp_grants_in(&ensure_config_dir()?, grants)
}

/// Loads the MCP grants under `config_dir`; a missing file returns defaults.
pub fn load_mcp_grants_in(config_dir: &Path) -> Result<McpGrants, String> {
    load_json_in(&mcp_grants_path(config_dir), "MCP grants")
}

/// Saves the MCP grants under `config_dir`, keeping every stored id as given.
pub fn save_mcp_grants_in(config_dir: &Path, grants: &McpGrants) -> Result<(), String> {
    write_private_json(&mcp_grants_path(config_dir), grants, "MCP grants", |raw| {
        parse_object_json::<McpGrants>(raw).map(|_| ())
    })
}

fn load_json_in<T>(path: &Path, label: &str) -> Result<T, String>
where
    T: DeserializeOwned + Default,
{
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => {
            return Err(format!(
                "Failed to read {label} at '{}': {error}",
                path.display()
            ));
        }
    };
    parse_object_json(&content).map_err(|error| {
        format!(
            "The {label} at '{}' are damaged: {error}. Repair or remove the file before retrying; defaults are not used.",
            path.display()
        )
    })
}

/// Parses a JSON object. Arrays and null are refused even when every field
/// has a default, because serde would otherwise treat `[]` as an empty object.
fn parse_object_json<T: DeserializeOwned>(content: &str) -> Result<T, String> {
    let value: serde_json::Value =
        serde_json::from_str(content).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("the file must contain a JSON object".to_string());
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn write_private_json<T>(
    path: &Path,
    value: &T,
    label: &str,
    validate_existing: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String>
where
    T: Serialize,
{
    let _edit = super::edit::lock()?;
    let known = serde_json::to_string_pretty(value)
        .map_err(|error| format!("Failed to serialize {label}: {error}"))?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return atomic_write_private(path, known);
        }
        Err(error) => {
            return Err(format!(
                "Cannot read {label} at '{}': {error}",
                path.display()
            ));
        }
    };
    validate_existing(&previous).map_err(|error| {
        format!(
            "The {label} at '{}' are damaged: {error}. Repair or remove the file before saving; defaults will not overwrite it.",
            path.display()
        )
    })?;
    let mut merged: Fields = serde_json::from_str(&known)
        .map_err(|error| format!("Failed to read {label} fields: {error}"))?;
    let old: Fields = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read {label} fields: {error}"))?;
    for (key, raw) in old {
        merged.entry(key).or_insert(raw);
    }
    let bytes = serde_json::to_vec_pretty(&merged)
        .map_err(|error| format!("Failed to serialize {label}: {error}"))?;
    atomic_write_private(path, bytes)
}

#[cfg(test)]
mod tests;
