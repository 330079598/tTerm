//! Windows uninstall cleans up user-level entries without running agent CLIs.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{
    LEGACY_SERVER_NAME, McpClient, SERVER_NAME, SetupEnvironment, bridge, clients, edits, jsonc,
};
use crate::agents::integration::json::{self, Json, Object};

// Recording the actual path also covers CODEX_HOME and other environment
// overrides that may be absent when Windows starts the uninstaller.
fn receipt(env: &SetupEnvironment, client: McpClient) -> Result<PathBuf, String> {
    Ok(bridge::stable_bridge_path(env)?.with_file_name(format!("tterm-{}.setup", client.id())))
}

pub(super) fn record(env: &SetupEnvironment, client: McpClient) -> Result<(), String> {
    let config = clients::config_path(env, client)?;
    crate::config::atomic::atomic_write(&receipt(env, client)?, config.to_string_lossy().as_bytes())
}

pub(super) fn forget(env: &SetupEnvironment, client: McpClient) -> Result<(), String> {
    remove_file(&receipt(env, client)?)
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove {}: {error}", path.display())),
    }
}

pub(super) fn clean(env: &SetupEnvironment, executable: &Path) -> Result<(), String> {
    let shim = bridge::stable_bridge_path(env)?;
    let pointer = shim.with_file_name(bridge::DESKTOP_PATH_FILE);
    // Multiple installations can share the per-user bridge. Only its current
    // owner may remove it or disconnect the agents that use it.
    let Some(owner) = edits::read_text(&pointer)? else {
        return Ok(());
    };
    if Path::new(&owner) != executable {
        return Ok(());
    }
    let mut errors = Vec::new();
    for client in McpClient::ALL {
        if let Err(error) = clean_client(env, client, &shim.to_string_lossy()) {
            errors.push(format!("{}: {error}", client.display_name()));
        }
    }
    if let Err(error) = remove_file(&shim) {
        errors.push(error);
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    remove_file(&pointer)?;
    if let Some(parent) = shim.parent() {
        // Other applications or the user may have added files to this directory.
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

fn clean_client(env: &SetupEnvironment, client: McpClient, shim: &str) -> Result<(), String> {
    let saved = edits::read_text(&receipt(env, client)?)?;
    let default = clients::config_path(env, client)?;
    let path = saved.as_deref().map(Path::new).unwrap_or(&default);
    if !path.is_absolute()
        || (path.file_name() != default.file_name()
            && !(client == McpClient::OpenCode
                && matches!(
                    path.file_name().and_then(|n| n.to_str()),
                    Some("opencode.json" | "opencode.jsonc")
                )))
    {
        return Err("Invalid MCP setup record. Check your agent settings.".into());
    }
    if let Some(text) = edits::read_text(path)? {
        if saved.is_none() && !text.contains(LEGACY_SERVER_NAME) {
            return Ok(());
        }
        // Older releases wrote lowercase entries before setup receipts existed.
        let names = if saved.is_some() {
            &[SERVER_NAME, LEGACY_SERVER_NAME][..]
        } else {
            &[LEGACY_SERVER_NAME][..]
        };
        if client == McpClient::Codex {
            clean_codex(path, &text, names, shim)?;
        } else {
            clean_json(path, &text, client, names, shim)?;
        }
    }
    forget(env, client)
}

fn clean_codex(path: &Path, text: &str, names: &[&str], shim: &str) -> Result<(), String> {
    let mut document = edits::parse_toml(path, text)?;
    let Some(servers) = document
        .get_mut("mcp_servers")
        .and_then(toml_edit::Item::as_table_mut)
    else {
        return Ok(());
    };
    let mut changed = false;
    for &name in names {
        let Some(entry) = servers.get(name).and_then(toml_edit::Item::as_table_like) else {
            continue;
        };
        if entry.len() == 2
            && entry.get("command").and_then(toml_edit::Item::as_str) == Some(shim)
            && entry
                .get("args")
                .and_then(toml_edit::Item::as_array)
                .is_some_and(|args| {
                    args.len() == 1
                        && args.get(0).and_then(toml_edit::Value::as_str) == Some("--mcp")
                })
        {
            servers.remove(name);
            changed = true;
        }
    }
    if changed {
        edits::write_text_with_backup(path, Some(text), &document.to_string())?;
    }
    Ok(())
}

fn clean_json(
    path: &Path,
    text: &str,
    client: McpClient,
    names: &[&str],
    shim: &str,
) -> Result<(), String> {
    let mut root = json::parse_object(&jsonc::strip_for_read(text))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let mut changed = false;
    if client == McpClient::OpenCode {
        if let Some(Json::Object(mcp)) = root.get_mut("mcp") {
            changed |= remove_matching(mcp, names, &edits::opencode_entry(shim, true));
            if let Some(Json::Object(servers)) = mcp.get_mut("servers") {
                changed |= remove_matching(servers, names, &edits::opencode_entry(shim, false));
            }
        }
    } else if let Some(Json::Object(servers)) = root.get_mut("mcpServers") {
        changed |= remove_matching(servers, names, &edits::server_entry(client, shim));
        // Agent CLIs may spell out the stdio type and an empty environment.
        if matches!(client, McpClient::ClaudeCode | McpClient::Antigravity) {
            let mut stdio = edits::server_entry(client, shim);
            if let Json::Object(entry) = &mut stdio {
                entry.insert("type".into(), Json::String("stdio".into()));
            }
            changed |= remove_matching(servers, names, &stdio);
            if let Json::Object(entry) = &mut stdio {
                entry.insert("env".into(), Json::Object(Object::new()));
            }
            changed |= remove_matching(servers, names, &stdio);
        }
    }
    if changed {
        if jsonc::contains_comments(text) {
            return Err(format!(
                "Remove tTerm manually from {} to preserve comments.",
                path.display()
            ));
        }
        json::write_object(path, &root)?;
    }
    Ok(())
}

fn remove_matching(servers: &mut Object, names: &[&str], expected: &Json) -> bool {
    let mut changed = false;
    for &name in names {
        if servers.get(name) == Some(expected) {
            servers.shift_remove(name);
            changed = true;
        }
    }
    changed
}
