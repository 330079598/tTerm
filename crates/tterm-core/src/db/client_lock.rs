//! The advisory lock the two clients take on the shared config directory.
//!
//! The Tauri and the GPUI build open the same SQLite database. Only one of
//! them may write it at a time, so each takes an exclusive lock on a file in
//! the config directory before it opens the database and keeps the guard for
//! the rest of its process lifetime. The holder writes its kind, pid and
//! version into the file, which lets the other client say who is running
//! instead of racing the database and corrupting it.
//!
//! The file is never truncated on open: a client that loses the lock still
//! reads the active holder's metadata, so truncating first would erase the
//! very information the conflict message reports.

use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The lock file shared by both clients inside the config directory.
pub const CLIENT_LOCK_FILE: &str = "tterm.client.lock";

/// Which client holds the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Tauri,
    Gpui,
}

impl ClientKind {
    /// The lowercase name stored in the lock file and shown in messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Tauri => "tauri",
            Self::Gpui => "gpui",
        }
    }
}

impl std::fmt::Display for ClientKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

/// Who held the lock when another client found it taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientLockHolder {
    pub client: ClientKind,
    pub pid: u32,
    pub version: String,
}

/// An occupied lock: its file and, when the metadata is readable, its holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientLockConflict {
    pub path: PathBuf,
    pub holder: Option<ClientLockHolder>,
}

impl ClientLockConflict {
    /// One line for logs and error details that names the running client.
    pub fn summary(&self) -> String {
        match self.holder.as_ref() {
            Some(holder) => format!(
                "the {} client (pid {}, version {}) holds the lock at '{}'; close it and start again",
                holder.client,
                holder.pid,
                holder.version,
                self.path.display()
            ),
            None => format!(
                "another client holds the lock at '{}'; close it and start again",
                self.path.display()
            ),
        }
    }
}

/// A held client lock. Dropping it releases the lock.
#[derive(Debug)]
pub struct ClientLockGuard {
    file: File,
    path: PathBuf,
}

impl ClientLockGuard {
    /// The lock file this guard holds.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ClientLockGuard {
    fn drop(&mut self) {
        // Closing the file releases the lock too; the explicit call keeps the
        // intent visible, and a failing handle is already as unlocked as it
        // gets.
        let _ = self.file.unlock();
    }
}

/// Takes the config directory's client lock for `client`.
///
/// The outer [`Result`] reports an I/O failure. The inner one reports another
/// client holding the lock: that is an expected outcome the caller turns into
/// a message rather than a failure, because the lock file is where a stale
/// holder is described.
pub fn acquire_client_lock(
    config_dir: &Path,
    client: ClientKind,
    version: &str,
) -> Result<Result<ClientLockGuard, ClientLockConflict>, String> {
    std::fs::create_dir_all(config_dir).map_err(|error| {
        format!(
            "Failed to create config directory '{}': {error}",
            config_dir.display()
        )
    })?;
    let path = config_dir.join(CLIENT_LOCK_FILE);
    // No `truncate`: a failed lock must leave the active holder's metadata in
    // place for the conflict message below.
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|error| format!("Failed to open client lock '{}': {error}", path.display()))?;
    match file.try_lock() {
        Ok(()) => {
            let holder = ClientLockHolder {
                client,
                pid: std::process::id(),
                version: version.to_owned(),
            };
            write_holder(&mut file, &holder).map_err(|error| {
                format!("Failed to write client lock '{}': {error}", path.display())
            })?;
            Ok(Ok(ClientLockGuard { file, path }))
        }
        Err(TryLockError::WouldBlock) => Ok(Err(ClientLockConflict {
            holder: read_holder(&path),
            path,
        })),
        Err(TryLockError::Error(error)) => {
            Err(format!("Failed to lock '{}': {error}", path.display()))
        }
    }
}

/// Replaces the lock file's contents with `holder`, shrinking a longer
/// previous entry so no trailing bytes make the JSON unreadable.
fn write_holder(file: &mut File, holder: &ClientLockHolder) -> std::io::Result<()> {
    let text = serde_json::to_string(holder).map_err(std::io::Error::other)?;
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(text.as_bytes())?;
    file.flush()
}

/// The holder stored in `path`; `None` when the file is unreadable or its
/// contents are not a holder, as after a crash mid-write.
fn read_holder(path: &Path) -> Option<ClientLockHolder> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn config_dir() -> TempDir {
        tempfile::tempdir().expect("create a temporary directory")
    }

    fn stored_holder(path: &Path) -> ClientLockHolder {
        let raw = std::fs::read_to_string(path).expect("read the lock file");
        serde_json::from_str(&raw).expect("parse the lock file")
    }

    #[test]
    fn acquire_creates_the_directory_and_writes_the_holder() {
        let root = config_dir();
        let directory = root.path().join("config");
        let guard = acquire_client_lock(&directory, ClientKind::Tauri, "1.2.3")
            .expect("locking a free file is not an I/O error")
            .expect("the first client gets the lock");

        assert_eq!(guard.path(), directory.join(CLIENT_LOCK_FILE));
        assert_eq!(
            stored_holder(guard.path()),
            ClientLockHolder {
                client: ClientKind::Tauri,
                pid: std::process::id(),
                version: "1.2.3".to_string(),
            }
        );
        assert_eq!(stored_holder(guard.path()).client.label(), "tauri");
    }

    #[test]
    fn second_acquire_reports_the_holder_without_touching_its_metadata() {
        let root = config_dir();
        let directory = root.path();
        let first = acquire_client_lock(directory, ClientKind::Gpui, "0.9.0")
            .expect("lock the free file")
            .expect("the first client gets the lock");

        let conflict = acquire_client_lock(directory, ClientKind::Tauri, "0.8.0")
            .expect("a held lock is not an I/O error")
            .expect_err("the second client must see the conflict");

        assert_eq!(conflict.path, directory.join(CLIENT_LOCK_FILE));
        let holder = conflict.holder.as_ref().expect("the holder is readable");
        assert_eq!(holder.client, ClientKind::Gpui);
        assert_eq!(holder.pid, std::process::id());
        assert_eq!(holder.version, "0.9.0");
        assert!(
            conflict.summary().contains("gpui"),
            "{}",
            conflict.summary()
        );
        // The failed attempt must leave the active holder in the file.
        assert_eq!(stored_holder(&conflict.path), *holder);
        drop(first);
    }

    #[test]
    fn dropping_the_guard_lets_the_other_client_take_the_lock() {
        let root = config_dir();
        let directory = root.path();
        let guard = acquire_client_lock(directory, ClientKind::Tauri, "1.0.0-old-checkout")
            .expect("lock the free file")
            .expect("the first client gets the lock");
        drop(guard);

        let guard = acquire_client_lock(directory, ClientKind::Gpui, "2.0.0")
            .expect("lock the released file")
            .expect("the lock was released");
        // The shorter entry also proves the previous, longer one was replaced.
        assert_eq!(
            stored_holder(guard.path()),
            ClientLockHolder {
                client: ClientKind::Gpui,
                pid: std::process::id(),
                version: "2.0.0".to_string(),
            }
        );
    }

    #[test]
    fn a_conflict_with_unreadable_metadata_still_reports_the_lock() {
        let root = config_dir();
        let directory = root.path();
        let path = directory.join(CLIENT_LOCK_FILE);
        for content in [&b""[..], &b"not a holder"[..]] {
            let mut holder = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path)
                .expect("open the lock file");
            holder.set_len(0).expect("truncate the lock file");
            holder.write_all(content).expect("write the metadata");
            holder.try_lock().expect("hold the lock");

            let conflict = acquire_client_lock(directory, ClientKind::Tauri, "1.0.0")
                .expect("a held lock is not an I/O error")
                .expect_err("the second client must see the conflict");

            assert_eq!(conflict.holder, None, "content: {content:?}");
            assert!(conflict.summary().contains("holds the lock"));
            holder.unlock().expect("release the lock");
        }
    }
}
