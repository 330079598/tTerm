//! Reading, adding and removing tTerm's server entry in each client's
//! user-level configuration format.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, Table};

use super::McpClient;
use super::SERVER_NAME;
use super::SetupEnvironment;
use super::clients;
use super::jsonc;
use crate::agents::integration::json::{self, Json, Object};

/// What a client's config currently says about tTerm.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ClientRead {
    pub(super) name: Option<&'static str>,
    pub(super) command: Option<String>,
}

// Keep existing names so that repairs preserve client permissions tied to the key.
fn server_name(contains: impl Fn(&str) -> bool) -> &'static str {
    if !contains(SERVER_NAME) && contains(super::LEGACY_SERVER_NAME) {
        super::LEGACY_SERVER_NAME
    } else {
        SERVER_NAME
    }
}

fn json_name(servers: &Object) -> &'static str {
    server_name(|key| servers.contains_key(key))
}

fn toml_name(servers: &Table) -> &'static str {
    server_name(|key| servers.contains_key(key))
}

/// Reads whether the client already has a tTerm entry and its command.
pub(super) fn read_client(env: &SetupEnvironment, client: McpClient) -> Result<ClientRead, String> {
    match client {
        McpClient::Codex => read_toml(env),
        McpClient::OpenCode => read_opencode(env),
        McpClient::ClaudeCode | McpClient::Cursor | McpClient::Pi | McpClient::Antigravity => {
            read_mcp_servers(env, client)
        }
    }
}

/// Adds or replaces only the tTerm entry.
pub(super) fn write_client(
    env: &SetupEnvironment,
    client: McpClient,
    shim: &str,
) -> Result<(), String> {
    match client {
        McpClient::Codex => write_toml(env, shim),
        McpClient::OpenCode => write_opencode(env, shim),
        McpClient::ClaudeCode | McpClient::Cursor | McpClient::Pi | McpClient::Antigravity => {
            write_mcp_servers(env, client, shim)
        }
    }
}

/// Deletes only the tTerm entry.
pub(super) fn remove_client(env: &SetupEnvironment, client: McpClient) -> Result<(), String> {
    match client {
        McpClient::Codex => remove_toml(env),
        McpClient::OpenCode => remove_opencode(env),
        McpClient::ClaudeCode | McpClient::Cursor | McpClient::Pi | McpClient::Antigravity => {
            remove_mcp_servers(env, client)
        }
    }
}

pub(super) fn server_entry(client: McpClient, shim: &str) -> Json {
    let mut entry = Object::new();
    if client == McpClient::Cursor {
        entry.insert("type".to_string(), Json::String("stdio".to_string()));
    }
    entry.insert("command".to_string(), Json::String(shim.to_string()));
    entry.insert(
        "args".to_string(),
        Json::Array(vec![Json::String("--mcp".to_string())]),
    );
    Json::Object(entry)
}

fn read_mcp_servers(env: &SetupEnvironment, client: McpClient) -> Result<ClientRead, String> {
    let path = clients::config_path(env, client)?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(ClientRead::default()),
        Err(error) => return Err(format!("Failed to read {}: {error}", path.display())),
    };
    let object =
        json::parse_object(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    mcp_servers_read(&object, &path)
}

fn mcp_servers_read(object: &Object, path: &Path) -> Result<ClientRead, String> {
    let Some(servers) = object.get("mcpServers") else {
        return Ok(ClientRead::default());
    };
    let Json::Object(servers) = servers else {
        return Err(format!(
            "{}: \"mcpServers\" must be a JSON object.",
            path.display()
        ));
    };
    let name = json_name(servers);
    let Some(entry) = servers.get(name) else {
        return Ok(ClientRead::default());
    };
    let command = match entry {
        Json::Object(entry) => entry
            .get("command")
            .and_then(Json::as_str)
            .map(str::to_string),
        _ => None,
    };
    Ok(ClientRead {
        name: Some(name),
        command,
    })
}

fn write_mcp_servers(env: &SetupEnvironment, client: McpClient, shim: &str) -> Result<(), String> {
    let path = clients::config_path(env, client)?;
    let current = read_object_for_edit(&path)?.1;
    let mut next = current.clone();
    let servers_item = next
        .entry("mcpServers".to_string())
        .or_insert_with(|| Json::Object(Object::new()));
    let Json::Object(servers) = servers_item else {
        return Err(format!(
            "{}: \"mcpServers\" must be a JSON object.",
            path.display()
        ));
    };
    servers.insert(json_name(servers).to_string(), server_entry(client, shim));
    if next != current {
        json::write_object(&path, &next)?;
    }
    Ok(())
}

fn remove_mcp_servers(env: &SetupEnvironment, client: McpClient) -> Result<(), String> {
    let path = clients::config_path(env, client)?;
    if !path.exists() {
        return Ok(());
    }
    let mut next = read_object_for_edit(&path)?.1;
    let removed = match next.get_mut("mcpServers") {
        None => false,
        Some(Json::Object(servers)) => servers.shift_remove(json_name(servers)).is_some(),
        Some(_) => {
            return Err(format!(
                "{}: \"mcpServers\" must be a JSON object.",
                path.display()
            ));
        }
    };
    if removed {
        json::write_object(&path, &next)?;
    }
    Ok(())
}

fn read_toml(env: &SetupEnvironment) -> Result<ClientRead, String> {
    let path = clients::config_path(env, McpClient::Codex)?;
    let Some(text) = read_text(&path)? else {
        return Ok(ClientRead::default());
    };
    let document = parse_toml(&path, &text)?;
    let Some(servers) = document.get("mcp_servers") else {
        return Ok(ClientRead::default());
    };
    let Some(servers) = servers.as_table() else {
        return Err(format!(
            "{}: \"mcp_servers\" must be a table.",
            path.display()
        ));
    };
    let name = toml_name(servers);
    let Some(entry) = servers.get(name) else {
        return Ok(ClientRead::default());
    };
    let command = entry
        .as_table()
        .and_then(|table| table.get("command"))
        .and_then(Item::as_str)
        .map(str::to_string);
    Ok(ClientRead {
        name: Some(name),
        command,
    })
}

fn write_toml(env: &SetupEnvironment, shim: &str) -> Result<(), String> {
    let path = clients::config_path(env, McpClient::Codex)?;
    let previous = read_text(&path)?;
    let mut document = match previous.as_deref() {
        Some(text) => parse_toml(&path, text)?,
        None => DocumentMut::new(),
    };
    let servers_item = document
        .as_table_mut()
        .entry("mcp_servers")
        .or_insert_with(|| Item::Table(Table::new()));
    let Some(servers) = servers_item.as_table_mut() else {
        return Err(format!(
            "{}: \"mcp_servers\" must be a table.",
            path.display()
        ));
    };
    let mut entry = Table::new();
    entry.insert("command", toml_edit::value(shim));
    let mut args = Array::new();
    args.push("--mcp");
    entry.insert("args", toml_edit::value(args));
    servers.insert(toml_name(servers), Item::Table(entry));
    let next = document.to_string();
    if previous.as_deref() != Some(next.as_str()) {
        write_text_with_backup(&path, previous.as_deref(), &next)?;
    }
    Ok(())
}

fn remove_toml(env: &SetupEnvironment) -> Result<(), String> {
    let path = clients::config_path(env, McpClient::Codex)?;
    let Some(previous) = read_text(&path)? else {
        return Ok(());
    };
    let mut document = parse_toml(&path, &previous)?;
    let removed = match document.get_mut("mcp_servers") {
        None => false,
        Some(item) => match item.as_table_mut() {
            Some(servers) => servers.remove(toml_name(servers)).is_some(),
            None => {
                return Err(format!(
                    "{}: \"mcp_servers\" must be a table.",
                    path.display()
                ));
            }
        },
    };
    if removed {
        let next = document.to_string();
        if next != previous {
            write_text_with_backup(&path, Some(&previous), &next)?;
        }
    }
    Ok(())
}

pub(super) fn parse_toml(path: &Path, text: &str) -> Result<DocumentMut, String> {
    text.parse::<DocumentMut>()
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn read_text(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to read {}: {error}", path.display())),
    }
}

fn read_object_for_edit(path: &Path) -> Result<(Option<String>, Object), String> {
    let Some(text) = read_text(path)? else {
        return Ok((None, Object::new()));
    };
    if jsonc::contains_comments(&text) {
        return Err(format!(
            "{} contains JSONC comments. Add the {} entry yourself; rewriting the file would drop the comments.",
            path.display(),
            SERVER_NAME
        ));
    }
    let object =
        json::parse_object(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((Some(text), object))
}

pub(super) fn write_text_with_backup(
    path: &Path,
    previous: Option<&str>,
    next: &str,
) -> Result<(), String> {
    let target = resolve_symlink(path);
    if let Some(previous) = previous {
        let backup = backup_path(&target);
        fs::write(&backup, previous)
            .map_err(|error| format!("Failed to back up to {}: {error}", backup.display()))?;
    }
    crate::config::atomic::atomic_write(&target, next)
}

fn resolve_symlink(path: &Path) -> PathBuf {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    }
}

fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tterm-bak");
    path.with_file_name(name)
}

fn read_opencode(env: &SetupEnvironment) -> Result<ClientRead, String> {
    let path = clients::config_path(env, McpClient::OpenCode)?;
    let Some(text) = read_text(&path)? else {
        return Ok(ClientRead::default());
    };
    let cleaned = jsonc::strip_for_read(&text);
    let object =
        json::parse_object(&cleaned).map_err(|error| format!("{}: {error}", path.display()))?;
    opencode_read_object(&object, &path)
}

fn opencode_read_object(object: &Object, path: &Path) -> Result<ClientRead, String> {
    let Some(mcp) = object.get("mcp") else {
        return Ok(ClientRead::default());
    };
    let Json::Object(mcp) = mcp else {
        return Err(format!(
            "{}: \"mcp\" must be a JSON object.",
            path.display()
        ));
    };
    if let Some(servers) = mcp.get("servers") {
        let Json::Object(servers) = servers else {
            return Err(format!(
                "{}: \"mcp.servers\" must be a JSON object.",
                path.display()
            ));
        };
        let name = json_name(servers);
        if let Some(entry) = servers.get(name) {
            return Ok(ClientRead {
                name: Some(name),
                command: opencode_entry_command(entry),
            });
        }
    }
    let name = json_name(mcp);
    if let Some(entry) = mcp.get(name) {
        return Ok(ClientRead {
            name: Some(name),
            command: opencode_entry_command(entry),
        });
    }
    Ok(ClientRead::default())
}

fn looks_like_opencode_server(entry: &Json) -> bool {
    let Json::Object(entry) = entry else {
        return false;
    };
    entry.contains_key("type") || entry.contains_key("command") || entry.contains_key("url")
}

fn opencode_entry_command(entry: &Json) -> Option<String> {
    let Json::Object(entry) = entry else {
        return None;
    };
    match entry.get("command")? {
        Json::String(command) => Some(command.clone()),
        Json::Array(values) => values.first().and_then(Json::as_str).map(str::to_string),
        _ => None,
    }
}

pub(super) fn opencode_entry(shim: &str, v1: bool) -> Json {
    let mut entry = Object::new();
    entry.insert("type".to_string(), Json::String("local".to_string()));
    entry.insert(
        "command".to_string(),
        Json::Array(vec![
            Json::String(shim.to_string()),
            Json::String("--mcp".to_string()),
        ]),
    );
    if v1 {
        entry.insert("enabled".to_string(), Json::Bool(true));
    }
    Json::Object(entry)
}

fn write_opencode(env: &SetupEnvironment, shim: &str) -> Result<(), String> {
    let path = clients::config_path(env, McpClient::OpenCode)?;
    let (_previous, current) = read_object_for_edit(&path)?;
    let mut next = current.clone();
    let mcp_item = next
        .entry("mcp".to_string())
        .or_insert_with(|| Json::Object(Object::new()));
    let Json::Object(mcp) = mcp_item else {
        return Err(format!(
            "{}: \"mcp\" must be a JSON object.",
            path.display()
        ));
    };
    let has_servers = mcp.contains_key("servers");
    // A direct server object means the older layout. Other `mcp` keys, such as
    // a V2 timeout, do not.
    let use_v1 = !has_servers && mcp.values().any(looks_like_opencode_server);
    if use_v1 {
        mcp.insert(json_name(mcp).to_string(), opencode_entry(shim, true));
    } else {
        let servers_item = mcp
            .entry("servers".to_string())
            .or_insert_with(|| Json::Object(Object::new()));
        let Json::Object(servers) = servers_item else {
            return Err(format!(
                "{}: \"mcp.servers\" must be a JSON object.",
                path.display()
            ));
        };
        servers.insert(json_name(servers).to_string(), opencode_entry(shim, false));
    }
    if next != current {
        json::write_object(&path, &next)?;
    }
    Ok(())
}

fn remove_opencode(env: &SetupEnvironment) -> Result<(), String> {
    let path = clients::config_path(env, McpClient::OpenCode)?;
    if !path.exists() {
        return Ok(());
    }
    let (_, mut next) = read_object_for_edit(&path)?;
    let Some(Json::Object(mcp)) = next.get_mut("mcp") else {
        return Ok(());
    };
    let mut removed = false;
    match mcp.get_mut("servers") {
        Some(Json::Object(servers)) => {
            removed = servers.shift_remove(json_name(servers)).is_some();
        }
        Some(_) => {
            return Err(format!(
                "{}: \"mcp.servers\" must be a JSON object.",
                path.display()
            ));
        }
        None => {}
    }
    let name = json_name(mcp);
    if matches!(mcp.get(name), Some(Json::Object(_))) {
        removed |= mcp.shift_remove(name).is_some();
    }
    if removed {
        json::write_object(&path, &next)?;
    }
    Ok(())
}
