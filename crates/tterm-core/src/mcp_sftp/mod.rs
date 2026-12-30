//! Isolated SFTP read and write operations for MCP.
//!
//! This service uses its own SSH connection pool and never touches the user's
//! SFTP drawer pool or tab connections. Every connection uses MCP's
//! non-interactive policy: pinned host keys only, no authentication prompts,
//! no agent forwarding and no sudo elevation.
//!
//! Reads live in `ops`, writes and directory mutations in `write`, streaming
//! transfers in `transfer`, and the service methods that run them on the
//! isolated pool in `write_service` and `transfer_service`.

mod ops;
#[cfg(test)]
mod tests;
pub mod transfer;
mod transfer_service;
pub mod write;
mod write_service;
pub mod write_types;

use crate::remote_exec::connect;
use crate::remote_exec::pool::{ConnectionKey, ConnectionPool};
use crate::sftp::internal::exec::cancelled;
use crate::sftp::internal::launcher::ChannelLauncher;
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::watch;

/// Smallest read budget accepted by [`McpSftpService::read`].
pub const MIN_READ_BYTES: usize = 1;
/// Largest read budget accepted by [`McpSftpService::read`].
pub const MAX_READ_BYTES: usize = 1_048_576;

const CANCELLED: &str = "SFTP operation cancelled";

/// Whether text content looks binary according to the shared NUL-byte rule.
///
/// `sftp_write` uses this same check as `sftp_read` before accepting content.
pub fn content_looks_binary(content: &str) -> bool {
    ops::looks_binary(content.as_bytes())
}

/// The kind of one remote SFTP entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpSftpEntryKind {
    /// A regular file.
    File,
    /// A directory.
    Directory,
    /// A symbolic link.
    Symlink,
    /// Any other file type.
    Other,
}

impl McpSftpEntryKind {
    /// The stable lowercase label used by MCP results.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }
}

/// One entry returned by [`McpSftpService::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpSftpEntry {
    /// The entry name within its directory.
    pub name: String,
    /// The entry kind.
    pub kind: McpSftpEntryKind,
    /// The size in bytes.
    pub size: u64,
    /// The permission string, when the server reported one.
    pub permissions: Option<String>,
    /// Modification time in Unix seconds, when reported.
    pub modified_at: Option<u64>,
    /// Symbolic link target, when the entry is a symlink.
    pub symlink_target: Option<String>,
}

/// Result of listing a remote directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpListOutcome {
    /// The listed directory path.
    pub path: String,
    /// The returned entries after filtering and limiting.
    pub entries: Vec<McpSftpEntry>,
    /// Whether more entries exist beyond the limit.
    pub truncated: bool,
}

/// Result of inspecting one remote path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpStatOutcome {
    /// The inspected path.
    pub path: String,
    /// Whether the path exists.
    pub exists: bool,
    /// The entry kind when the path exists.
    pub kind: Option<McpSftpEntryKind>,
    /// The size in bytes when known.
    pub size: Option<u64>,
    /// The permission string when available.
    pub permissions: Option<String>,
    /// Modification time in Unix seconds when available.
    pub modified_at: Option<u64>,
    /// Symbolic link target when the path is a symlink.
    pub symlink_target: Option<String>,
}

/// Result of reading text from one remote file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpReadOutcome {
    /// The remote file path.
    pub path: String,
    /// The starting byte offset.
    pub offset: u64,
    /// The decoded text.
    pub text: String,
    /// How many bytes were returned from the remote.
    pub bytes_read: u64,
    /// Whether more content remains after this chunk.
    pub truncated: bool,
}

/// Runs isolated MCP SFTP reads over a dedicated, non-interactive SSH pool.
#[derive(Clone)]
pub struct McpSftpService {
    connection: ConnectionContext,
    secrets: SecretStoreState,
    pool: Arc<ConnectionPool>,
}

impl McpSftpService {
    /// Builds a service around the app's SSH context and saved-password vault.
    pub fn new(connection: ConnectionContext, secrets: SecretStoreState) -> Self {
        Self {
            connection,
            secrets,
            pool: Arc::new(ConnectionPool::default()),
        }
    }

    /// Lists one remote directory with hidden-file filtering and a limit.
    pub async fn list(
        &self,
        host_id: &str,
        path: &str,
        limit: usize,
        show_hidden: bool,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpListOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(
            &mut cancel,
            ops::list(sftp.as_ref(), path, limit, show_hidden),
        )
        .await;
        close_session(&sftp).await;
        result
    }

    /// Returns metadata for one remote path, or `exists: false` when missing.
    pub async fn stat(
        &self,
        host_id: &str,
        path: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpStatOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(&mut cancel, ops::stat(sftp.as_ref(), path)).await;
        close_session(&sftp).await;
        result
    }

    /// Reads a chunk of text from one remote file.
    pub async fn read(
        &self,
        host_id: &str,
        path: &str,
        offset: u64,
        max_bytes: usize,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpReadOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(
            &mut cancel,
            ops::read(sftp.as_ref(), path, offset, max_bytes),
        )
        .await;
        close_session(&sftp).await;
        result
    }

    /// Closes every pooled MCP connection immediately.
    pub async fn close_all(&self) {
        self.pool.close_all().await;
    }

    async fn open_session(
        &self,
        host_id: &str,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<Arc<SftpSession>, String> {
        if *cancel.borrow() {
            return Err(CANCELLED.to_string());
        }
        let secrets = self.secrets.clone();
        let host_id_owned = host_id.to_string();
        let plan = race_cancel(
            cancel,
            crate::core::blocking::run_blocking(move || {
                connect::resolve_plan(&host_id_owned, &secrets)
            }),
        )
        .await?;
        let mode = connect::enforce_host_key_policy(crate::ssh::host_key_policy::current());
        let key = ConnectionKey::for_plan(&plan);
        let pooled = race_cancel(
            cancel,
            self.pool.acquire(key, || async {
                connect::connect_plan(&self.connection, &plan, mode).await
            }),
        )
        .await?;
        let launcher = ChannelLauncher::default();
        race_cancel(cancel, launcher.open_sftp_session(pooled.handle().as_ref())).await
    }
}

async fn race_cancel<T>(
    cancel: &mut watch::Receiver<bool>,
    future: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let mut future = std::pin::pin!(future);
    tokio::select! {
        biased;
        () = cancelled(cancel) => Err(CANCELLED.to_string()),
        result = &mut future => result,
    }
}

async fn close_session(sftp: &SftpSession) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), sftp.close()).await;
}
