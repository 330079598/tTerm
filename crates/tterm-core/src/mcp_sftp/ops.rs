//! SFTP protocol operations and pure helpers for the isolated MCP service.

use super::{
    MAX_READ_BYTES, MIN_READ_BYTES, McpSftpEntry, McpSftpEntryKind, SftpListOutcome,
    SftpReadOutcome, SftpStatOutcome,
};
use crate::sftp::internal::connection::map_sftp_error;
use crate::sftp::internal::paths::{join_remote_path, normalize_remote_path};
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::Metadata;
use russh_sftp::protocol::StatusCode;
use std::io::SeekFrom;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// More than this share of NUL bytes marks a chunk as binary.
const NUL_BINARY_PERCENT: usize = 10;

fn is_not_found(error: &SftpError) -> bool {
    matches!(error, SftpError::Status(status) if status.status_code == StatusCode::NoSuchFile)
}

pub(super) fn list_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        ".".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn required_path(path: &str, action: &str) -> Result<String, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        Err(format!("A remote path is required for {action}."))
    } else {
        Ok(trimmed.to_string())
    }
}

fn entry_kind(metadata: &Metadata) -> McpSftpEntryKind {
    if metadata.is_symlink() {
        McpSftpEntryKind::Symlink
    } else if metadata.is_dir() {
        McpSftpEntryKind::Directory
    } else if metadata.is_regular() {
        McpSftpEntryKind::File
    } else {
        McpSftpEntryKind::Other
    }
}

fn permissions(metadata: &Metadata) -> Option<String> {
    metadata
        .permissions
        .map(|_| metadata.permissions().to_string())
}

fn modified_at(metadata: &Metadata) -> Option<u64> {
    metadata.mtime.map(u64::from)
}

/// Clamps a read request to the supported byte range.
pub(super) fn effective_max_bytes(max_bytes: usize) -> usize {
    max_bytes.clamp(MIN_READ_BYTES, MAX_READ_BYTES)
}

/// Whether a chunk looks like binary content by its NUL-byte ratio.
pub(super) fn looks_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let nul_count = bytes.iter().filter(|&&byte| byte == 0).count();
    nul_count.saturating_mul(100) > bytes.len().saturating_mul(NUL_BINARY_PERCENT)
}

pub(super) fn binary_content_error(path: &str, offset: u64) -> String {
    format!(
        "Refusing to read binary content from '{path}' at offset {offset}: more than \
         {NUL_BINARY_PERCENT}% of the requested bytes are NUL bytes. sftp_read only returns \
         text files; choose a text file or a different offset."
    )
}

pub(super) fn prepare_entries(
    mut entries: Vec<McpSftpEntry>,
    show_hidden: bool,
    limit: usize,
) -> (Vec<McpSftpEntry>, bool) {
    if !show_hidden {
        entries.retain(|entry| !entry.name.starts_with('.'));
    }
    entries.sort_by(|left, right| {
        let left_dir = matches!(left.kind, McpSftpEntryKind::Directory);
        let right_dir = matches!(right.kind, McpSftpEntryKind::Directory);
        right_dir
            .cmp(&left_dir)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });
    let truncated = entries.len() > limit;
    entries.truncate(limit);
    (entries, truncated)
}

pub(super) async fn list(
    sftp: &SftpSession,
    path: &str,
    limit: usize,
    show_hidden: bool,
) -> Result<SftpListOutcome, String> {
    let requested = list_path(path);
    let canonical = sftp
        .canonicalize(requested)
        .await
        .map_err(map_sftp_error)?
        .to_string();
    let mut entries = Vec::new();
    for entry in sftp.read_dir(&canonical).await.map_err(map_sftp_error)? {
        let metadata = entry.metadata();
        let name = entry.file_name().to_string();
        let kind = entry_kind(&metadata);
        let symlink_target = if matches!(kind, McpSftpEntryKind::Symlink) {
            let entry_path = join_remote_path(&canonical, &name);
            sftp.read_link(entry_path)
                .await
                .ok()
                .map(|target| target.to_string())
        } else {
            None
        };
        entries.push(McpSftpEntry {
            name,
            kind,
            size: metadata.size.unwrap_or(0),
            permissions: permissions(&metadata),
            modified_at: modified_at(&metadata),
            symlink_target,
        });
    }
    let (entries, truncated) = prepare_entries(entries, show_hidden, limit);
    Ok(SftpListOutcome {
        path: normalize_remote_path(&canonical),
        entries,
        truncated,
    })
}

pub(super) async fn stat(sftp: &SftpSession, path: &str) -> Result<SftpStatOutcome, String> {
    let path = required_path(path, "sftp_stat")?;
    let metadata = match sftp.symlink_metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) if is_not_found(&error) => {
            return Ok(SftpStatOutcome {
                path,
                exists: false,
                kind: None,
                size: None,
                permissions: None,
                modified_at: None,
                symlink_target: None,
            });
        }
        Err(error) => return Err(map_sftp_error(error)),
    };
    let kind = entry_kind(&metadata);
    let symlink_target = if matches!(kind, McpSftpEntryKind::Symlink) {
        sftp.read_link(&path)
            .await
            .ok()
            .map(|target| target.to_string())
    } else {
        None
    };
    Ok(SftpStatOutcome {
        path,
        exists: true,
        kind: Some(kind),
        size: metadata.size,
        permissions: permissions(&metadata),
        modified_at: modified_at(&metadata),
        symlink_target,
    })
}

pub(super) async fn read(
    sftp: &SftpSession,
    path: &str,
    offset: u64,
    max_bytes: usize,
) -> Result<SftpReadOutcome, String> {
    let path = required_path(path, "sftp_read")?;
    let max_bytes = effective_max_bytes(max_bytes);
    let mut file = sftp
        .open(&path)
        .await
        .map_err(|error| format!("Failed to open remote file '{path}': {error}"))?;
    let metadata = file.metadata().await.map_err(map_sftp_error)?;
    if metadata.is_dir() {
        let _ = file.close().await;
        return Err(format!(
            "'{path}' is a directory and cannot be read as a file"
        ));
    }
    if offset > 0 {
        file.seek(SeekFrom::Start(offset)).await.map_err(|error| {
            format!("Failed to seek remote file '{path}' to offset {offset}: {error}")
        })?;
    }
    let mut bytes = Vec::new();
    let read_limit = (max_bytes as u64).saturating_add(1);
    (&mut file)
        .take(read_limit)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| format!("Failed to read remote file '{path}': {error}"))?;
    let _ = file.close().await;
    let truncated = bytes.len() > max_bytes;
    if truncated {
        bytes.truncate(max_bytes);
    }
    if looks_binary(&bytes) {
        return Err(binary_content_error(&path, offset));
    }
    let bytes_read = bytes.len() as u64;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(SftpReadOutcome {
        path,
        offset,
        text,
        bytes_read,
        truncated,
    })
}
