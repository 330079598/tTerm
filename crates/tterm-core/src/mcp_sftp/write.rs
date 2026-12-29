//! SFTP write, directory, remove and rename protocol operations for MCP.

use super::ops::{looks_binary, required_path};
use super::write_types::{
    SftpMkdirOutcome, SftpPrepareWriteOutcome, SftpRemoveOutcome, SftpRenameOutcome,
    SftpWriteBaseline, SftpWriteInput, SftpWriteOutcome,
};
use crate::sftp::internal::api::delete::is_dangerous_delete_path;
use crate::sftp::internal::connection::map_sftp_error;
use crate::sftp::view::format::MAX_EDIT_FILE_BYTES;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::fs::Metadata;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Maximum text size accepted by `sftp_write`, matching the editor limit.
pub const MAX_WRITE_BYTES: usize = MAX_EDIT_FILE_BYTES as usize;
/// Permission bits requested when `sftp_write` creates a new file.
pub const NEW_FILE_MODE: u32 = 0o644;

fn is_not_found(error: &SftpError) -> bool {
    matches!(error, SftpError::Status(status) if status.status_code == StatusCode::NoSuchFile)
}

async fn lstat_or_none(sftp: &SftpSession, path: &str) -> Result<Option<Metadata>, String> {
    match sftp.symlink_metadata(path).await {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if is_not_found(&error) => Ok(None),
        Err(error) => Err(map_sftp_error(error)),
    }
}

fn symlink_error(path: &str) -> String {
    format!(
        "Refusing to write to '{path}' because it is a symlink. sftp_write never replaces or follows a symlink."
    )
}

fn not_regular_file_error(path: &str, metadata: &Metadata) -> String {
    if metadata.is_dir() {
        format!("'{path}' is a directory; sftp_write only writes regular files.")
    } else {
        format!("'{path}' is not a regular file; sftp_write only writes regular files.")
    }
}

fn modified_at(metadata: &Metadata) -> Option<u64> {
    metadata.mtime.map(u64::from)
}

fn baseline_from(metadata: &Metadata) -> SftpWriteBaseline {
    SftpWriteBaseline {
        exists: true,
        size: metadata.size.unwrap_or(0),
        modified_at: modified_at(metadata),
    }
}

fn missing_baseline() -> SftpWriteBaseline {
    SftpWriteBaseline {
        exists: false,
        size: 0,
        modified_at: None,
    }
}

fn format_mtime(value: Option<u64>) -> String {
    value
        .map(|seconds| seconds.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn check_expected_mtime(
    path: &str,
    metadata: &Metadata,
    expected_mtime: Option<u64>,
) -> Result<(), String> {
    let Some(expected) = expected_mtime else {
        return Ok(());
    };
    let actual = modified_at(metadata);
    if actual != Some(expected) {
        return Err(format!(
            "Refusing to write '{path}': expected_mtime {expected} does not match the remote modification time {}.",
            format_mtime(actual)
        ));
    }
    Ok(())
}

fn baseline_changed_error(
    path: &str,
    expected: &SftpWriteBaseline,
    actual: Option<&Metadata>,
) -> String {
    let actual_size = actual.and_then(|metadata| metadata.size).unwrap_or(0);
    let actual_mtime = actual.and_then(modified_at);
    format!(
        "Refusing to write '{path}': the remote file changed after it was previewed for approval (expected size {}, mtime {}; found size {}, mtime {}). Read the file again with sftp_read and retry.",
        expected.size,
        format_mtime(expected.modified_at),
        actual_size,
        format_mtime(actual_mtime)
    )
}

async fn read_previous_text(sftp: &SftpSession, path: &str, size: u64) -> Option<String> {
    if size > MAX_WRITE_BYTES as u64 {
        return None;
    }
    let mut file = sftp.open(path).await.ok()?;
    let mut bytes = Vec::new();
    let limit = (MAX_WRITE_BYTES as u64).saturating_add(1);
    let result = (&mut file).take(limit).read_to_end(&mut bytes).await.ok();
    let _ = file.close().await;
    result?;
    if bytes.len() > MAX_WRITE_BYTES || looks_binary(&bytes) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Inspects the target and prepares the preview/baseline used before approval.
pub(super) async fn prepare_write(
    sftp: &SftpSession,
    path: &str,
    create_only: bool,
    expected_mtime: Option<u64>,
) -> Result<SftpPrepareWriteOutcome, String> {
    let path = required_path(path, "sftp_write")?;
    let metadata = lstat_or_none(sftp, &path).await?;
    let Some(metadata) = metadata else {
        return Ok(SftpPrepareWriteOutcome {
            path,
            baseline: missing_baseline(),
            previous_text: None,
        });
    };
    if metadata.is_symlink() {
        return Err(symlink_error(&path));
    }
    if !metadata.is_regular() {
        return Err(not_regular_file_error(&path, &metadata));
    }
    if create_only {
        return Err(format!(
            "Refusing to create '{path}': create_only is true and the path already exists."
        ));
    }
    check_expected_mtime(&path, &metadata, expected_mtime)?;
    let baseline = baseline_from(&metadata);
    let previous_text = read_previous_text(sftp, &path, baseline.size).await;
    Ok(SftpPrepareWriteOutcome {
        path,
        baseline,
        previous_text,
    })
}

async fn write_file(
    sftp: &SftpSession,
    path: &str,
    content: &str,
    create_new: bool,
) -> Result<(), String> {
    let mut file = if create_new {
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
        .map_err(|error| format!("Failed to create remote file '{path}': {error}"))?
    } else {
        sftp.open_with_flags_and_attributes(
            path,
            OpenFlags::WRITE | OpenFlags::TRUNCATE,
            FileAttributes::empty(),
        )
        .await
        .map_err(|error| format!("Failed to open remote file '{path}' for writing: {error}"))?
    };
    file.write_all(content.as_bytes())
        .await
        .map_err(|error| format!("Failed to write remote file '{path}': {error}"))?;
    file.flush()
        .await
        .map_err(|error| format!("Failed to flush remote file '{path}': {error}"))?;
    file.sync_all().await.map_err(map_sftp_error)?;
    file.close()
        .await
        .map_err(|error| format!("Failed to close remote file '{path}': {error}"))?;
    Ok(())
}

/// Writes text to one regular file after re-checking the preview baseline.
pub(super) async fn write(
    sftp: &SftpSession,
    input: SftpWriteInput,
) -> Result<SftpWriteOutcome, String> {
    let path = required_path(&input.path, "sftp_write")?;
    let content_bytes = input.content.len();
    if content_bytes > MAX_WRITE_BYTES {
        return Err(format!(
            "Refusing to write '{path}': content is {content_bytes} bytes, above the {MAX_WRITE_BYTES} byte limit."
        ));
    }
    if looks_binary(input.content.as_bytes()) {
        return Err(format!(
            "Refusing to write binary content to '{path}': sftp_write only accepts text files."
        ));
    }
    let metadata = lstat_or_none(sftp, &path).await?;
    if let Some(metadata) = metadata.as_ref() {
        if metadata.is_symlink() {
            return Err(symlink_error(&path));
        }
        if !metadata.is_regular() {
            return Err(not_regular_file_error(&path, metadata));
        }
    }
    let baseline = &input.baseline;
    if !baseline.exists {
        if let Some(metadata) = metadata.as_ref() {
            if input.create_only {
                return Err(format!(
                    "Refusing to create '{path}': create_only is true and the path already exists."
                ));
            }
            return Err(baseline_changed_error(&path, baseline, Some(metadata)));
        }
        write_file(sftp, &path, &input.content, true).await?;
    } else {
        let Some(metadata) = metadata.as_ref() else {
            return Err(baseline_changed_error(&path, baseline, None));
        };
        if !metadata.is_regular()
            || metadata.size.unwrap_or(0) != baseline.size
            || modified_at(metadata) != baseline.modified_at
        {
            return Err(baseline_changed_error(&path, baseline, Some(metadata)));
        }
        check_expected_mtime(&path, metadata, input.expected_mtime)?;
        write_file(sftp, &path, &input.content, false).await?;
    }
    let next = lstat_or_none(sftp, &path)
        .await?
        .ok_or_else(|| format!("Remote file '{path}' disappeared after writing."))?;
    Ok(SftpWriteOutcome {
        path,
        bytes_written: content_bytes as u64,
        created: !baseline.exists,
        size: next.size.unwrap_or(content_bytes as u64),
        modified_at: modified_at(&next),
    })
}

/// Creates exactly one directory and fails when the path already exists.
pub(super) async fn mkdir(sftp: &SftpSession, path: &str) -> Result<SftpMkdirOutcome, String> {
    let path = required_path(path, "sftp_mkdir")?;
    if is_dangerous_delete_path(&path) {
        return Err(format!(
            "Refusing to create directory at dangerous path '{path}'."
        ));
    }
    if lstat_or_none(sftp, &path).await?.is_some() {
        return Err(format!(
            "Refusing to create directory '{path}': it already exists."
        ));
    }
    sftp.create_dir(&path)
        .await
        .map_err(|error| format!("Failed to create directory '{path}': {error}"))?;
    Ok(SftpMkdirOutcome { path })
}

fn normalize_trimmed(path: &str) -> String {
    path.trim().to_string()
}

/// Removes one file or one empty directory, never recursively.
pub(super) async fn remove(sftp: &SftpSession, path: &str) -> Result<SftpRemoveOutcome, String> {
    let path = normalize_trimmed(path);
    if is_dangerous_delete_path(&path) {
        return Err(format!("Refusing to remove dangerous path '{path}'."));
    }
    let Some(metadata) = lstat_or_none(sftp, &path).await? else {
        return Err(format!("Remote path '{path}' does not exist."));
    };
    if metadata.is_dir() {
        let mut entries = sftp
            .read_dir(&path)
            .await
            .map_err(|error| format!("Failed to inspect directory '{path}': {error}"))?;
        let non_empty = entries.any(|entry| {
            let name = entry.file_name();
            name != "." && name != ".."
        });
        if non_empty {
            return Err(format!(
                "Refusing to remove '{path}': it is a non-empty directory. sftp_remove only removes empty directories; remove its contents first."
            ));
        }
        sftp.remove_dir(&path)
            .await
            .map_err(|error| format!("Failed to remove directory '{path}': {error}"))?;
    } else {
        sftp.remove_file(&path)
            .await
            .map_err(|error| format!("Failed to remove '{path}': {error}"))?;
    }
    Ok(SftpRemoveOutcome { path })
}

/// Renames or moves one path and refuses an existing destination.
pub(super) async fn rename(
    sftp: &SftpSession,
    source: &str,
    destination: &str,
) -> Result<SftpRenameOutcome, String> {
    let source = normalize_trimmed(source);
    let destination = normalize_trimmed(destination);
    if is_dangerous_delete_path(&source) {
        return Err(format!(
            "Refusing to rename dangerous source path '{source}'."
        ));
    }
    if is_dangerous_delete_path(&destination) {
        return Err(format!(
            "Refusing to rename to dangerous destination path '{destination}'."
        ));
    }
    if lstat_or_none(sftp, &source).await?.is_none() {
        return Err(format!("Remote source path '{source}' does not exist."));
    }
    if lstat_or_none(sftp, &destination).await?.is_some() {
        return Err(format!(
            "Refusing to rename '{source}': destination '{destination}' already exists. sftp_rename does not overwrite existing paths."
        ));
    }
    sftp.rename(&source, &destination)
        .await
        .map_err(|error| format!("Failed to rename '{source}' to '{destination}': {error}"))?;
    Ok(SftpRenameOutcome {
        source,
        destination,
    })
}
