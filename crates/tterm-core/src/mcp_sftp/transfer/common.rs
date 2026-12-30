//! Shared validation, metadata and temporary-file helpers for MCP transfers.

use super::super::ops::required_path;
use super::super::write::NEW_FILE_MODE;
use super::super::{CANCELLED, race_cancel};
use super::check_size_limit;
use crate::sftp::internal::api::delete::is_dangerous_delete_path;
use crate::sftp::internal::connection::map_sftp_error;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::{File as SftpFile, Metadata};
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::fs::{self, File, OpenOptions};
use tokio::sync::watch;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) fn ensure_not_cancelled(cancel: &watch::Receiver<bool>) -> Result<(), String> {
    if *cancel.borrow() {
        Err(CANCELLED.to_string())
    } else {
        Ok(())
    }
}

pub(super) fn required_remote_path(path: &str, action: &str) -> Result<String, String> {
    let path = required_path(path, action)?;
    if is_dangerous_delete_path(&path) {
        return Err(format!(
            "Refusing to transfer dangerous remote path '{path}'."
        ));
    }
    Ok(path)
}

fn is_not_found(error: &SftpError) -> bool {
    matches!(error, SftpError::Status(status) if status.status_code == StatusCode::NoSuchFile)
}

pub(super) async fn lstat_or_none(
    sftp: &SftpSession,
    path: &str,
) -> Result<Option<Metadata>, String> {
    match sftp.symlink_metadata(path).await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if is_not_found(&error) => Ok(None),
        Err(error) => Err(map_sftp_error(error)),
    }
}

pub(super) fn modified_at(metadata: &Metadata) -> Option<u64> {
    metadata.mtime.map(u64::from)
}

fn remote_symlink_error(path: &str, operation: &str) -> String {
    format!(
        "Refusing to transfer to or from '{path}' because it is a symlink. {operation} never follows or replaces a symlink."
    )
}

fn remote_kind_error(path: &str, operation: &str, metadata: &Metadata) -> String {
    if metadata.is_dir() {
        format!("'{path}' is a directory; {operation} only transfers regular files.")
    } else {
        format!("'{path}' is not a regular file; {operation} only transfers regular files.")
    }
}

pub(super) fn hex_digest(digest: Sha256) -> String {
    let mut hex = String::with_capacity(64);
    for byte in digest.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub(super) async fn create_temp_file(parent_dir: &Path) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    for _ in 0..16 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let name = format!(".tterm-mcp-dl-{pid}-{sequence}.part");
        let path = parent_dir.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        match options.open(&path).await {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Failed to create temporary download file in '{}': {error}",
                    parent_dir.display()
                ));
            }
        }
    }
    Err(format!(
        "Failed to create a unique temporary download file in '{}'.",
        parent_dir.display()
    ))
}

pub(super) async fn remove_temp_file(path: &Path) {
    let _ = fs::remove_file(path).await;
}

pub(super) async fn local_target_state(display: &str, target: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(target).await {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "Refusing to download to '{display}' because it is a symlink. sftp_download never follows or replaces a symlink."
                ));
            }
            if metadata.is_dir() {
                return Err(format!(
                    "'{display}' is a directory; sftp_download only writes regular files."
                ));
            }
            if !metadata.is_file() {
                return Err(format!(
                    "'{display}' is not a regular file; sftp_download only writes regular files."
                ));
            }
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "Failed to inspect local download target '{display}': {error}"
        )),
    }
}

pub(super) async fn replace_local_target(
    temp_path: &Path,
    target_path: &Path,
    local_path: &str,
    target_existed: bool,
) -> Result<(), String> {
    #[cfg(windows)]
    if target_existed {
        fs::remove_file(target_path).await.map_err(|error| {
            format!("Failed to replace existing local file '{local_path}': {error}")
        })?;
    }
    #[cfg(not(windows))]
    let _ = target_existed;
    fs::rename(temp_path, target_path).await.map_err(|error| {
        format!("Failed to move downloaded file into place at '{local_path}': {error}")
    })
}

pub(super) async fn inspect_remote_download(
    sftp: &SftpSession,
    path: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Metadata, String> {
    let metadata = race_cancel(cancel, lstat_or_none(sftp, path)).await?;
    let Some(metadata) = metadata else {
        return Err(format!("Remote file '{path}' does not exist."));
    };
    if metadata.is_symlink() {
        return Err(remote_symlink_error(path, "sftp_download"));
    }
    if !metadata.is_regular() {
        return Err(remote_kind_error(path, "sftp_download", &metadata));
    }
    Ok(metadata)
}

pub(super) async fn inspect_remote_upload_target(
    sftp: &SftpSession,
    path: &str,
    overwrite: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Option<Metadata>, String> {
    let metadata = race_cancel(cancel, lstat_or_none(sftp, path)).await?;
    if let Some(metadata) = metadata.as_ref() {
        if metadata.is_symlink() {
            return Err(remote_symlink_error(path, "sftp_upload"));
        }
        if !metadata.is_regular() {
            return Err(remote_kind_error(path, "sftp_upload", metadata));
        }
        if !overwrite {
            return Err(format!(
                "Refusing to upload to '{path}': the remote file already exists. Set overwrite: true to replace it."
            ));
        }
    }
    Ok(metadata)
}

pub(super) async fn inspect_local_source(local: &Path, display: &str) -> Result<u64, String> {
    let metadata = fs::symlink_metadata(local)
        .await
        .map_err(|error| format!("Failed to inspect local file '{display}': {error}"))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "Refusing to upload '{display}' because it is a symlink. sftp_upload never follows a symlink."
        ));
    }
    if metadata.is_dir() {
        return Err(format!(
            "'{display}' is a directory; sftp_upload only uploads regular files."
        ));
    }
    if !metadata.is_file() {
        return Err(format!(
            "'{display}' is not a regular file; sftp_upload only uploads regular files."
        ));
    }
    let size = metadata.len();
    check_size_limit(display, size)?;
    Ok(size)
}

pub(super) async fn open_remote_for_upload(
    sftp: &SftpSession,
    path: &str,
    create_new: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpFile, String> {
    let future = async {
        if create_new {
            let attributes = FileAttributes {
                permissions: Some(NEW_FILE_MODE),
                ..FileAttributes::empty()
            };
            sftp.open_with_flags_and_attributes(
                path,
                OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE,
                attributes,
            )
            .await
            .map_err(|error| format!("Failed to create remote file '{path}': {error}"))
        } else {
            sftp.open_with_flags_and_attributes(
                path,
                OpenFlags::WRITE | OpenFlags::TRUNCATE,
                FileAttributes::empty(),
            )
            .await
            .map_err(|error| format!("Failed to open remote file '{path}' for writing: {error}"))
        }
    };
    race_cancel(cancel, future).await
}
