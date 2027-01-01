//! One-click agent setup, the stable MCP bridge path, client config edits and
//! stale bridge detection and repair.
//!
//! Everything here works on files and environment values only, so it can run
//! off the UI thread and be tested in temporary directories.

mod bridge;
mod cli;
mod clients;
mod edits;
mod env;
mod jsonc;
#[cfg(test)]
mod tests;
#[cfg(any(windows, test))]
mod uninstall;

use std::path::{Path, PathBuf};

pub use bridge::configuration_snippet;
pub(super) use env::SetupEnvironment;

/// The MCP server name used for new client configurations.
pub const SERVER_NAME: &str = "tTerm";
const LEGACY_SERVER_NAME: &str = "tterm";

/// The AI clients one-click setup knows how to configure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum McpClient {
    /// Claude Code.
    ClaudeCode,
    /// OpenAI Codex.
    Codex,
    /// Cursor.
    Cursor,
    /// OpenCode.
    OpenCode,
    /// pi.
    Pi,
    /// Antigravity CLI.
    Antigravity,
}

impl McpClient {
    /// Every supported client in the setup page's display order.
    pub const ALL: [Self; 6] = [
        Self::ClaudeCode,
        Self::Codex,
        Self::Cursor,
        Self::OpenCode,
        Self::Pi,
        Self::Antigravity,
    ];

    /// A stable lowercase identifier for element ids and diagnostics.
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
            Self::Antigravity => "antigravity",
        }
    }

    /// The product name shown beside the client's button.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::Pi => "pi",
            Self::Antigravity => "Antigravity CLI",
        }
    }
}

/// The setup state of one supported client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientSetupStatus {
    /// Which client this row describes.
    pub client: McpClient,
    /// Whether the client is installed or has run on this computer.
    pub detected: bool,
    /// Whether the client already has a tTerm server entry.
    pub configured: bool,
    /// Whether that entry points at an old or missing bridge.
    pub stale: bool,
    /// The user-level config file, when its path could be resolved.
    pub config_path: Option<String>,
    /// The configured command, when it could be read.
    pub command: Option<String>,
    /// Why the config could not be read, when it is damaged.
    pub error: Option<String>,
}

/// The bridge path and every client's detection and configuration state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupStatus {
    /// The current stable bridge path.
    pub bridge_path: PathBuf,
    /// One row per supported client.
    pub clients: Vec<ClientSetupStatus>,
}

/// Resolves the stable bridge path from the current environment.
pub fn stable_bridge_path() -> Result<PathBuf, String> {
    let env = SetupEnvironment::current();
    bridge::stable_bridge_path(&env)
}

/// Installs or refreshes the stable bridge for the running executable.
pub fn refresh_bridge_shim() -> Result<PathBuf, String> {
    let env = SetupEnvironment::current();
    let executable = bridge::application_executable()?;
    refresh_bridge_shim_in(&env, &executable)
}

/// Reads every client's detection and configuration state.
pub fn setup_status() -> Result<SetupStatus, String> {
    setup_status_in(&SetupEnvironment::current())
}

/// Installs or refreshes the bridge and adds tTerm to one client.
pub fn add_client(client: McpClient) -> Result<(), String> {
    let env = SetupEnvironment::current();
    let executable = bridge::application_executable()?;
    add_client_in(&env, &executable, client)
}

/// Removes this Windows installation's MCP integrations before the executable is deleted.
#[cfg(windows)]
pub fn uninstall_mcp() -> Result<(), String> {
    uninstall::clean(
        &SetupEnvironment::current(),
        &bridge::application_executable()?,
    )
}

/// Removes tTerm from one client.
pub fn remove_client(client: McpClient) -> Result<(), String> {
    remove_client_in(&SetupEnvironment::current(), client)
}

/// Refreshes the bridge and repairs one client's stale entry.
pub fn repair_client(client: McpClient) -> Result<(), String> {
    let env = SetupEnvironment::current();
    let executable = bridge::application_executable()?;
    repair_client_in(&env, &executable, client)
}

/// Refreshes the bridge and repairs every stale client entry.
pub fn repair_stale_clients() -> Result<(), String> {
    let env = SetupEnvironment::current();
    let executable = bridge::application_executable()?;
    repair_stale_clients_in(&env, &executable)
}

/// Refreshes the bridge and returns the generic JSON snippet for it.
pub fn refresh_and_configuration_snippet() -> Result<String, String> {
    let shim = refresh_bridge_shim()?;
    configuration_snippet(&shim)
}

fn setup_status_in(env: &SetupEnvironment) -> Result<SetupStatus, String> {
    let bridge_path = bridge::stable_bridge_path(env)?;
    let broken_shim = bridge::shim_is_broken(&bridge_path);
    let bridge_text = bridge_path.to_string_lossy();
    let mut clients = Vec::with_capacity(McpClient::ALL.len());
    for client in McpClient::ALL {
        let detected = clients::detected(env, client);
        let config_path = clients::config_path(env, client)
            .ok()
            .map(|path| path.display().to_string());
        let (read, error) = match edits::read_client(env, client) {
            Ok(read) => (Some(read), None),
            Err(error) => (None, Some(error)),
        };
        let configured = read.as_ref().is_some_and(|read| read.name.is_some());
        let command = read.and_then(|read| read.command);
        let stale = configured && (command.as_deref() != Some(bridge_text.as_ref()) || broken_shim);
        clients.push(ClientSetupStatus {
            client,
            detected,
            configured,
            stale,
            config_path,
            command,
            error,
        });
    }
    Ok(SetupStatus {
        bridge_path,
        clients,
    })
}

fn refresh_bridge_shim_in(env: &SetupEnvironment, executable: &Path) -> Result<PathBuf, String> {
    bridge::refresh_shim(env, executable)
}

fn add_client_in(
    env: &SetupEnvironment,
    executable: &Path,
    client: McpClient,
) -> Result<(), String> {
    let shim = bridge::refresh_shim(env, executable)?;
    let shim = shim
        .to_str()
        .ok_or_else(|| "The MCP bridge path is not valid UTF-8.".to_string())?;
    if !cli::try_add(env, client, shim).is_some_and(|result| result.is_ok()) {
        edits::write_client(env, client, shim)?;
    }
    #[cfg(any(windows, test))]
    uninstall::record(env, client)?;
    Ok(())
}

fn remove_client_in(env: &SetupEnvironment, client: McpClient) -> Result<(), String> {
    if !cli::try_remove(env, client).is_some_and(|result| result.is_ok()) {
        edits::remove_client(env, client)?;
    }
    #[cfg(any(windows, test))]
    uninstall::forget(env, client)?;
    Ok(())
}

fn repair_client_in(
    env: &SetupEnvironment,
    executable: &Path,
    client: McpClient,
) -> Result<(), String> {
    let status = setup_status_in(env)?;
    let Some(client_status) = status.clients.iter().find(|row| row.client == client) else {
        return Err(format!("Unknown MCP client '{}'.", client.id()));
    };
    if let Some(error) = &client_status.error {
        return Err(error.clone());
    }
    let stale = client_status.stale;
    let shim = bridge::refresh_shim(env, executable)?;
    if !stale {
        return Ok(());
    }
    let shim = shim
        .to_str()
        .ok_or_else(|| "The MCP bridge path is not valid UTF-8.".to_string())?;
    edits::write_client(env, client, shim)
}

fn repair_stale_clients_in(env: &SetupEnvironment, executable: &Path) -> Result<(), String> {
    let status = setup_status_in(env)?;
    let stale: Vec<McpClient> = status
        .clients
        .iter()
        .filter(|row| row.stale)
        .map(|row| row.client)
        .collect();
    let shim = bridge::refresh_shim(env, executable)?;
    let shim = shim
        .to_str()
        .ok_or_else(|| "The MCP bridge path is not valid UTF-8.".to_string())?;
    for client in stale {
        edits::write_client(env, client, shim)?;
    }
    Ok(())
}
