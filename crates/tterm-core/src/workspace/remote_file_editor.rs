//! Remote file editor tabs, from `src/components/TTermApp/useTabOpeners.ts`.
//!
//! A remote file is opened in a tab of its own. The same file opened through
//! another connection, or through the same connection as root, is another
//! tab, because the bytes and the permission to read them differ. The tab
//! keeps where it came from and what it shows so the drawer can open it again
//! without starting a session.

use serde_json::{Map, Value};

use crate::sftp::entry::SftpDirectoryEntry;
use crate::workspace::tab::{Tab, TabConnection, TabType};

/// The port an SSH connection uses when it names none.
const DEFAULT_SSH_PORT: u16 = 22;

/// The key that tells one remote file's connection from another's.
///
/// A saved connection is known by its profile; a quick connection by the
/// account it logs in as. Working as root is part of the identity, so the same
/// path opened as the user and as root is two files.
pub fn connection_key(connection: &TabConnection) -> String {
    let identity = if connection.sftp_sudo == Some(true) {
        ":sudo"
    } else {
        ""
    };
    if let Some(profile_id) = connection
        .profile_id
        .as_deref()
        .filter(|profile_id| !profile_id.is_empty())
    {
        return format!("profile:{profile_id}{identity}");
    }
    let host = connection.host.as_deref().map(str::trim).unwrap_or("");
    let username = connection.username.as_deref().map(str::trim).unwrap_or("");
    let port = connection.port.unwrap_or(u32::from(DEFAULT_SSH_PORT));
    format!("target:{username}@{host}:{port}{identity}")
}

/// The label a remote editor shows for its connection: the saved profile's
/// name, or the trimmed account and the port when it is not SSH's default.
pub fn connection_label(connection: &TabConnection) -> Option<String> {
    let profile_name = connection
        .profile_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    if let Some(name) = profile_name {
        return Some(name.to_owned());
    }
    let host = connection.host.as_deref().map(str::trim)?;
    if host.is_empty() {
        return None;
    }
    let username = connection
        .username
        .as_deref()
        .filter(|username| !username.is_empty());
    let user_host = match username {
        Some(username) => format!("{username}@{host}"),
        None => host.to_owned(),
    };
    match connection.port {
        Some(port) if port != 0 && port != u32::from(DEFAULT_SSH_PORT) => {
            Some(format!("{user_host}:{port}"))
        }
        _ => Some(user_host),
    }
}

/// Builds the tab that opens `entry` over `connection`.
///
/// `id` is the workspace's saved tab id. The tab carries the source session
/// and the file's metadata so a later load can ask for the same file through
/// the same identity, exactly as the WebView's `handleOpenRemoteFile` does.
pub fn remote_file_tab(
    id: impl Into<String>,
    source_tab_id: &str,
    connection: &TabConnection,
    entry: &SftpDirectoryEntry,
) -> Tab {
    let mut tab = Tab::new(id, entry.name.clone(), TabType::RemoteFileEditor);
    tab.set_is_modified(Some(false));
    tab.set_connection(Some(connection.clone()));
    tab.set_remote_file(Some(remote_file_metadata(source_tab_id, connection, entry)));
    crate::workspace::tabs_state::ensure_tab_defaults(&tab)
}

/// Whether `tab` is the editor for `path` over `expected_key`.
///
/// A saved tab carries its key; an older one that does not is judged by the
/// connection it kept, as the WebView's fallback does.
pub fn is_editor_for(tab: &Tab, expected_key: &str, path: &str) -> bool {
    if tab.tab_type != TabType::RemoteFileEditor {
        return false;
    }
    let Some(remote_file) = tab.remote_file.as_ref().and_then(Value::as_object) else {
        return false;
    };
    let same_path = remote_file.get("path").and_then(Value::as_str) == Some(path);
    let same_connection = match remote_file.get("connectionKey").and_then(Value::as_str) {
        Some(key) => key == expected_key,
        None => {
            let fallback = tab
                .connection
                .as_ref()
                .map(connection_key)
                .unwrap_or_else(|| connection_key(&TabConnection::default()));
            fallback == expected_key
        }
    };
    same_path && same_connection
}

/// The `remoteFile` object a remote editor tab keeps.
fn remote_file_metadata(
    source_tab_id: &str,
    connection: &TabConnection,
    entry: &SftpDirectoryEntry,
) -> Value {
    let mut remote_file = Map::new();
    remote_file.insert("sourceTabId".into(), source_tab_id.to_owned().into());
    for (key, value) in [
        ("profileId", connection.profile_id.clone()),
        ("profileName", connection.profile_name.clone()),
        ("connectionLabel", connection_label(connection)),
        ("host", connection.host.clone()),
    ] {
        if let Some(value) = value {
            remote_file.insert(key.into(), value.into());
        }
    }
    remote_file.insert("connectionKey".into(), connection_key(connection).into());
    remote_file.insert("path".into(), entry.path.clone().into());
    remote_file.insert("fileName".into(), entry.name.clone().into());
    remote_file.insert("size".into(), entry.size.unwrap_or(0).into());
    if let Some(modified_at) = entry.modified_at {
        remote_file.insert("modifiedAt".into(), modified_at.into());
    }
    Value::Object(remote_file)
}
