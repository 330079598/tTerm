//! Remembers temporary SSH targets between launches.
//!
//! The launcher offers a target again only after it reached a shell. This
//! module keeps what `ssh` needs to rebuild it: the endpoint, any jump host
//! endpoints and the time of use. The typed input, key paths, passwords,
//! passphrases, authentication methods and saved profiles never reach the
//! database row or the history file.
//!
//! The rules match `src/lib/quickConnect.ts`: the last used target is first, a
//! reused target moves to the front instead of repeating, and the list keeps
//! [`QUICK_CONNECT_RECENTS_LIMIT`] entries. The list lives in the shared
//! `frontend.recent_quick_connections` row, in the same `RecentQuickConnection`
//! shape the WebView keeps in `localStorage`, so an upgraded Tauri client reads
//! what a native client recorded and the other way around. A history file
//! written before the move to the database is read until the first new write
//! replaces it.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::atomic::atomic_write;
use crate::config::paths::ensure_config_dir;
use crate::connections::quick_connect::{
    JumpHostConnection, QUICK_CONNECT_RECENTS_LIMIT, QuickConnectEndpoint, QuickConnection,
    format_endpoint,
};
use crate::db::Database;
use crate::db::meta;
use crate::frontend_state::FRONTEND_RECENT_QUICK_CONNECTIONS_KEY;
use rusqlite::Connection;

/// The history file older versions wrote, read until the shared row exists.
pub const QUICK_CONNECT_RECENTS_FILE: &str = "quick-connect-recents.json";

/// The command key of the shared frontend-state contract that holds the list.
const FRONTEND_RECENT_QUICK_CONNECTIONS_STATE_KEY: &str = "recentQuickConnections";

/// Serializes the read-modify-write of the one file. Concurrent records,
/// forgets and clears must not lose each other's updates, and a reader must
/// never see a lost update.
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// One jump host a remembered target went through, without its credentials.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentQuickConnectJump {
    pub username: String,
    pub host: String,
    pub port: u16,
}

/// A jump host of a remembered target, in the WebView's
/// `RecentQuickConnection` shape. Only the endpoint is kept; the authentication
/// starts at `auto` every time.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecentQuickConnectionJumpRow {
    host: String,
    port: u16,
    username: String,
    auth_method: String,
}

/// One remembered target in the WebView's `RecentQuickConnection` shape: the
/// title the launcher shows, the endpoint, the jump endpoints and the time,
/// without any credential.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RecentQuickConnectionRow {
    title: String,
    username: String,
    host: String,
    port: u16,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    jump_hosts: Vec<RecentQuickConnectionJumpRow>,
    last_used_at: i64,
}

/// A temporary SSH target the launcher offers again.
///
/// Only these fields are stored, so a password, key path or authentication
/// method cannot be written by accident.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentQuickConnectTarget {
    pub username: String,
    pub host: String,
    pub port: u16,
    /// Empty for a direct connection; omitted from the file when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jump_hosts: Vec<RecentQuickConnectJump>,
    /// Unix milliseconds of the last use.
    pub last_used_at: i64,
}

impl RecentQuickConnectTarget {
    /// A direct target, with no jump host.
    pub fn new(
        username: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        last_used_at: i64,
    ) -> Self {
        Self {
            username: username.into(),
            host: host.into(),
            port,
            jump_hosts: Vec::new(),
            last_used_at,
        }
    }

    /// The safe record of a connection that reached a shell. Key paths,
    /// authentication methods and the other connection fields are dropped;
    /// the launcher asks for authentication again when it reopens the target.
    pub fn from_connection(connection: &QuickConnection, last_used_at: i64) -> Self {
        let jump_hosts = connection
            .jump_hosts
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|jump| RecentQuickConnectJump {
                username: jump.username.clone(),
                host: jump.host.clone(),
                port: jump.port,
            })
            .collect();
        Self {
            username: connection.username.clone(),
            host: connection.host.clone(),
            port: connection.port,
            jump_hosts,
            last_used_at,
        }
    }

    /// The connection the launcher reopens: authentication starts at `auto`
    /// and no key path or jump credential is carried over.
    pub fn connection(&self) -> QuickConnection {
        let endpoint = QuickConnectEndpoint {
            username: Some(self.username.clone()),
            host: self.host.clone(),
            port: Some(self.port),
        };
        QuickConnection {
            title: format_endpoint(&endpoint),
            username: self.username.clone(),
            host: self.host.clone(),
            port: self.port,
            private_key_path: None,
            agent_forward: None,
            keepalive_interval_secs: None,
            keepalive_count_max: None,
            jump_hosts: (!self.jump_hosts.is_empty()).then(|| {
                self.jump_hosts
                    .iter()
                    .map(|jump| JumpHostConnection {
                        host: jump.host.clone(),
                        port: jump.port,
                        username: jump.username.clone(),
                        auth_method: "auto".to_owned(),
                        private_key_path: None,
                    })
                    .collect()
            }),
        }
    }

    /// The entry the WebView's `RecentQuickConnection` list keeps. The title
    /// is formatted from the endpoint, and the jump hosts carry the `auto`
    /// method the launcher will try again.
    fn stored_row(&self) -> RecentQuickConnectionRow {
        let endpoint = QuickConnectEndpoint {
            username: Some(self.username.clone()),
            host: self.host.clone(),
            port: Some(self.port),
        };
        RecentQuickConnectionRow {
            title: format_endpoint(&endpoint),
            username: self.username.clone(),
            host: self.host.clone(),
            port: self.port,
            jump_hosts: self
                .jump_hosts
                .iter()
                .map(|jump| RecentQuickConnectionJumpRow {
                    host: jump.host.clone(),
                    port: jump.port,
                    username: jump.username.clone(),
                    auth_method: "auto".to_owned(),
                })
                .collect(),
            last_used_at: self.last_used_at,
        }
    }

    /// The identity `recentKey` uses: the endpoint and the jump endpoints.
    fn key(&self) -> String {
        let jumps = self
            .jump_hosts
            .iter()
            .map(|jump| format!("{}@{}:{}", jump.username, jump.host, jump.port))
            .collect::<Vec<_>>()
            .join(",");
        format!("{}@{}:{}|{}", self.username, self.host, self.port, jumps)
    }

    /// The rule [`parse`] applies when it reads the file back, so recording a
    /// target under another rule could store what the next launch drops.
    fn is_valid(&self) -> bool {
        !self.username.is_empty()
            && !self.host.is_empty()
            && self.port != 0
            && self
                .jump_hosts
                .iter()
                .all(|jump| !jump.username.is_empty() && !jump.host.is_empty() && jump.port != 0)
    }

    /// The endpoint as a person reads it. The parts are printed as they are,
    /// so a rejected target still shows which host and port it named.
    fn label(&self) -> String {
        endpoint_label(&self.username, &self.host, self.port)
    }

    /// The first part [`Self::is_valid`] rejects, as a phrase for an error
    /// message. Only fields of this type appear here, and it stores no
    /// credential, so nothing secret can reach the message.
    fn invalid_reason(&self) -> String {
        if self.username.is_empty() {
            return "the username is empty".to_owned();
        }
        if self.host.is_empty() {
            return "the host is empty".to_owned();
        }
        if self.port == 0 {
            return "the port is 0".to_owned();
        }
        let Some((index, jump)) =
            self.jump_hosts.iter().enumerate().find(|(_, jump)| {
                jump.username.is_empty() || jump.host.is_empty() || jump.port == 0
            })
        else {
            // Only reachable if `is_valid` and this function disagree.
            return "the endpoint is not usable".to_owned();
        };
        let problem = if jump.username.is_empty() {
            "the username is empty"
        } else if jump.host.is_empty() {
            "the host is empty"
        } else {
            "the port is 0"
        };
        format!(
            "jump host {} ({}) has {problem}",
            index + 1,
            endpoint_label(&jump.username, &jump.host, jump.port)
        )
    }
}

/// Names an endpoint for an error message as `username@host:port`.
fn endpoint_label(username: &str, host: &str, port: u16) -> String {
    format!("{username}@{host}:{port}")
}

/// Moves a reused target to the front and keeps the newest
/// [`QUICK_CONNECT_RECENTS_LIMIT`].
pub fn add_recent_quick_connect_target(
    recents: &[RecentQuickConnectTarget],
    target: &RecentQuickConnectTarget,
) -> Vec<RecentQuickConnectTarget> {
    let key = target.key();
    let mut next = vec![target.clone()];
    next.extend(recents.iter().filter(|recent| recent.key() != key).cloned());
    next.truncate(QUICK_CONNECT_RECENTS_LIMIT);
    next
}

/// Reads the remembered targets, newest first.
///
/// The shared `app_meta` row wins. When it was never written, the history
/// file older versions kept is read instead. A missing row and a missing file
/// are an empty history; entries this version cannot use are dropped.
pub fn load_recent_quick_connect_targets() -> Result<Vec<RecentQuickConnectTarget>, String> {
    match crate::db::get() {
        Ok(database) => {
            load_recent_quick_connect_targets_from_db(database, history_path().ok().as_deref())
        }
        Err(_) => load_at(&history_path()?),
    }
}

/// Reads the remembered targets from `database`, newest first, falling back to
/// `legacy_path` when the shared row was never written.
pub fn load_recent_quick_connect_targets_from_db(
    database: &Database,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    database.read(|connection| read_from_db(connection, legacy_path))
}

/// Records `target` as just used and returns the stored list.
pub fn record_recent_quick_connect_target(
    target: &RecentQuickConnectTarget,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    match crate::db::get() {
        Ok(database) => record_recent_quick_connect_target_in_db(
            database,
            target,
            history_path().ok().as_deref(),
        ),
        Err(_) => record_at(&history_path()?, target),
    }
}

/// Records `target` in `database` as just used and returns the stored list.
///
/// The read, the update and the write share one transaction. A legacy file is
/// read only when the shared row does not exist yet, and the merged list is
/// then stored under the shared key.
pub fn record_recent_quick_connect_target_in_db(
    database: &Database,
    target: &RecentQuickConnectTarget,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    ensure_recordable(target)?;
    database.write(|transaction| record_in_db(transaction, target, legacy_path))
}

/// Forgets one remembered target and returns the stored list.
pub fn forget_recent_quick_connect_target(
    target: &RecentQuickConnectTarget,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    match crate::db::get() {
        Ok(database) => forget_recent_quick_connect_target_in_db(
            database,
            target,
            history_path().ok().as_deref(),
        ),
        Err(_) => forget_at(&history_path()?, target),
    }
}

/// Forgets one remembered target in `database` and returns the stored list.
pub fn forget_recent_quick_connect_target_in_db(
    database: &Database,
    target: &RecentQuickConnectTarget,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    database.write(|transaction| forget_in_db(transaction, target, legacy_path))
}

/// Forgets every remembered target, leaving saved profiles and saved recents
/// alone.
pub fn clear_recent_quick_connect_targets() -> Result<(), String> {
    match crate::db::get() {
        Ok(database) => {
            clear_recent_quick_connect_targets_in_db(database, history_path().ok().as_deref())
        }
        Err(_) => clear_at(&history_path()?),
    }
}

/// Forgets every remembered target in `database` by storing the empty list.
///
/// The shared row is written, never deleted, so a later read cannot fall back
/// to a stale history file. `legacy_path` is accepted for symmetry with the
/// other helpers: clearing does not depend on the file, so a missing or
/// unreadable one cannot block it.
pub fn clear_recent_quick_connect_targets_in_db(
    database: &Database,
    legacy_path: Option<&Path>,
) -> Result<(), String> {
    database.write(|transaction| clear_in_db(transaction, legacy_path))
}

/// Reads the shared row, or the history file when the row was never written.
///
/// A row that exists but does not parse is an empty list: it is not a reason
/// to resurrect the stale file it replaced.
fn read_from_db(
    connection: &Connection,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    let Some(raw) = meta::get_raw(connection, FRONTEND_RECENT_QUICK_CONNECTIONS_KEY)? else {
        return match legacy_path {
            Some(path) => load_at(path),
            None => Ok(Vec::new()),
        };
    };
    Ok(match serde_json::from_str::<Value>(&raw) {
        Ok(value) => parse_value(&value),
        Err(_) => Vec::new(),
    })
}

/// Writes the list as the WebView's `RecentQuickConnection` array under the
/// shared key. Clearing writes the empty array instead of deleting the row.
fn save_to_db(connection: &Connection, recents: &[RecentQuickConnectTarget]) -> Result<(), String> {
    let value = serde_json::to_value(
        recents
            .iter()
            .map(RecentQuickConnectTarget::stored_row)
            .collect::<Vec<RecentQuickConnectionRow>>(),
    )
    .map_err(|error| format!("Failed to serialize the recent quick connections: {error}"))?;
    crate::frontend_state::write_value(
        connection,
        FRONTEND_RECENT_QUICK_CONNECTIONS_STATE_KEY,
        &value,
    )
}

fn record_in_db(
    connection: &Connection,
    target: &RecentQuickConnectTarget,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    let recents = read_from_db(connection, legacy_path)?;
    let next = add_recent_quick_connect_target(&recents, target);
    save_to_db(connection, &next)?;
    Ok(next)
}

fn forget_in_db(
    connection: &Connection,
    target: &RecentQuickConnectTarget,
    legacy_path: Option<&Path>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    let recents = read_from_db(connection, legacy_path)?;
    let next = remove_recent_quick_connect_target(&recents, target);
    // A target that was already gone needs no rewrite, so a stale read cannot
    // replace an entry another writer stored in the meantime.
    if next.len() == recents.len() {
        return Ok(next);
    }
    save_to_db(connection, &next)?;
    Ok(next)
}

fn clear_in_db(connection: &Connection, _legacy_path: Option<&Path>) -> Result<(), String> {
    save_to_db(connection, &[])
}

/// Removes the entry with the same endpoint and jump endpoints. The label and
/// the last use are not identity, so a different user, port or jump route on
/// the same host keeps its entry.
pub fn remove_recent_quick_connect_target(
    recents: &[RecentQuickConnectTarget],
    target: &RecentQuickConnectTarget,
) -> Vec<RecentQuickConnectTarget> {
    let key = target.key();
    recents
        .iter()
        .filter(|recent| recent.key() != key)
        .cloned()
        .collect()
}

fn history_path() -> Result<PathBuf, String> {
    Ok(ensure_config_dir()?.join(QUICK_CONNECT_RECENTS_FILE))
}

fn load_at(path: &Path) -> Result<Vec<RecentQuickConnectTarget>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(format!(
                "Cannot read the recent quick connections at '{}': {error}",
                path.display()
            ));
        }
    };
    Ok(parse(&bytes))
}

/// Records `target` and returns the stored list.
///
/// The target is checked first, with the rule the read-back uses. A target that
/// rule would drop is rejected before the file is read or written, so it cannot
/// evict a remembered entry and cannot create the file on a first use.
fn record_at(
    path: &Path,
    target: &RecentQuickConnectTarget,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    ensure_recordable(target)?;
    let _guard = WRITE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let recents = load_at(path)?;
    let next = add_recent_quick_connect_target(&recents, target);
    save_at(path, &next)?;
    Ok(next)
}

/// Forgets `target` and returns the stored list. The read and the write share
/// [`WRITE_LOCK`] with recording and clearing, so a concurrent record cannot
/// lose its entry to this rewrite.
fn forget_at(
    path: &Path,
    target: &RecentQuickConnectTarget,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    forget_with(path, target, save_at)
}

fn forget_with(
    path: &Path,
    target: &RecentQuickConnectTarget,
    save: impl FnOnce(&Path, &[RecentQuickConnectTarget]) -> Result<(), String>,
) -> Result<Vec<RecentQuickConnectTarget>, String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let recents = load_at(path)?;
    let next = remove_recent_quick_connect_target(&recents, target);
    // A target that was already gone needs no rewrite, so a stale row cannot
    // replace an entry another writer stored in the meantime.
    if next.len() == recents.len() {
        return Ok(next);
    }
    save(path, &next)?;
    Ok(next)
}

/// Forgets every target. An unreadable history fails without being replaced.
fn clear_at(path: &Path) -> Result<(), String> {
    clear_with(path, save_at)
}

fn clear_with(
    path: &Path,
    save: impl FnOnce(&Path, &[RecentQuickConnectTarget]) -> Result<(), String>,
) -> Result<(), String> {
    let _guard = WRITE_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = load_at(path)?;
    save(path, &[])
}

/// Refuses a target [`RecentQuickConnectTarget::is_valid`] would drop on the
/// next read, so recording cannot store what the launcher could not offer.
fn ensure_recordable(target: &RecentQuickConnectTarget) -> Result<(), String> {
    if target.is_valid() {
        return Ok(());
    }
    Err(format!(
        "Cannot remember the quick connection '{}': {}. Correct it and try again.",
        target.label(),
        target.invalid_reason()
    ))
}

fn parse(bytes: &[u8]) -> Vec<RecentQuickConnectTarget> {
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => parse_value(&value),
        Err(_) => Vec::new(),
    }
}

/// Reads the usable entries out of a JSON array, whether the WebView or an
/// older history file wrote it. Extra fields such as `title`, `authMethod` and
/// `privateKeyPath` are ignored, so nothing secret survives the conversion.
fn parse_value(value: &Value) -> Vec<RecentQuickConnectTarget> {
    let Value::Array(items) = value else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .filter(RecentQuickConnectTarget::is_valid)
        .take(QUICK_CONNECT_RECENTS_LIMIT)
        .collect()
}

fn save_at(path: &Path, recents: &[RecentQuickConnectTarget]) -> Result<(), String> {
    save_with(path, recents, |path, content| atomic_write(path, content))
}

/// Serializes the whole list and hands it to `write` once. The production
/// writer replaces the file atomically, so a failed write leaves the previous
/// file untouched instead of truncating it first.
fn save_with(
    path: &Path,
    recents: &[RecentQuickConnectTarget],
    write: impl FnOnce(&Path, &[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let content = serde_json::to_vec_pretty(recents)
        .map_err(|error| format!("Failed to serialize the recent quick connections: {error}"))?;
    write(path, &content)
}

#[cfg(test)]
mod tests;
