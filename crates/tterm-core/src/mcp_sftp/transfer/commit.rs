//! Overwrites stay private until the server can atomically replace the original.

use russh_sftp::client::SftpSession;
use russh_sftp::client::fs::{File, Metadata};
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use uuid::Uuid;

use super::super::{race_cancel, write::NEW_FILE_MODE};
use super::TRANSFER_CHUNK_BYTES;
use super::common::{ensure_not_cancelled, hex_digest};
use crate::sftp::internal::connection::map_sftp_error;

fn staging_path(path: &str) -> String {
    let parent = path.rfind('/').map_or("", |i| &path[..=i]);
    format!("{parent}.tterm-mcp-{}.part", Uuid::new_v4())
}

/// A short or growing upload must not replace the approved file.
async fn copy_exact(
    mut source: impl AsyncRead + Unpin,
    mut output: File,
    size: u64,
) -> Result<String, String> {
    let mut buffer = vec![0; TRANSFER_CHUNK_BYTES];
    let mut remaining = size;
    let mut digest = Sha256::new();
    loop {
        let n = source
            .read(&mut buffer)
            .await
            .map_err(|e| format!("Cannot read upload source: {e}"))?;
        if n == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(n as u64)
            .ok_or("The upload source grew during transfer.")?;
        digest.update(&buffer[..n]);
        output
            .write_all(&buffer[..n])
            .await
            .map_err(|e| format!("Remote write failed: {e}"))?;
    }
    if remaining != 0 {
        return Err("The upload source shrank during transfer.".into());
    }
    output
        .flush()
        .await
        .map_err(|e| format!("Remote flush failed: {e}"))?;
    output.sync_all().await.map_err(map_sftp_error)?;
    output
        .close()
        .await
        .map_err(|e| format!("Remote close failed: {e}"))?;
    Ok(hex_digest(digest))
}

async fn inspect(sftp: &SftpSession, path: &str) -> Result<Metadata, String> {
    let metadata = sftp.symlink_metadata(path).await.map_err(map_sftp_error)?;
    if !metadata.is_regular() {
        return Err(format!("'{path}' is no longer a regular file."));
    }
    Ok(metadata)
}

async fn verify_replacement(
    sftp: &SftpSession,
    path: &str,
    temp: &str,
    old: &Metadata,
    size: u64,
) -> Result<Metadata, String> {
    let mode = old
        .permissions
        .ok_or("Cannot verify destination permissions. Save under a new name.")?
        & 0o7777;
    if mode & 0o7000 != 0 {
        return Err("Refusing to copy special permission bits. Save under a new name.".into());
    }
    let staged = inspect(sftp, temp).await?;
    if staged.uid != old.uid || staged.gid != old.gid {
        return Err("Cannot retain the original owner and group. Save under a new name.".into());
    }
    sftp.set_metadata(
        temp,
        FileAttributes {
            permissions: Some(mode),
            ..FileAttributes::empty()
        },
    )
    .await
    .map_err(map_sftp_error)?;
    let staged = inspect(sftp, temp).await?;
    if staged.size != Some(size)
        || staged.uid != old.uid
        || staged.gid != old.gid
        || staged.permissions != old.permissions
    {
        return Err("Could not verify the replacement file size, owner or permissions. Save under a new name.".into());
    }
    let current = inspect(sftp, path).await?;
    if current.size != old.size
        || current.mtime != old.mtime
        || current.permissions != old.permissions
        || current.uid != old.uid
        || current.gid != old.gid
    {
        return Err(format!(
            "'{path}' changed during transfer. Read the file and try again."
        ));
    }
    Ok(staged)
}

/// Only new files use the destination name directly, always with exclusive create.
pub(in crate::mcp_sftp) async fn write_remote(
    sftp: &SftpSession,
    path: &str,
    old: Option<&Metadata>,
    source: impl AsyncRead + Unpin,
    size: u64,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(Metadata, String), String> {
    ensure_not_cancelled(cancel)?;
    let target = if old.is_some() {
        staging_path(path)
    } else {
        path.to_owned()
    };
    let mode = if old.is_some() { 0o600 } else { NEW_FILE_MODE };
    let output = sftp
        .open_with_flags_and_attributes(
            target.as_str(),
            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::EXCLUDE,
            FileAttributes {
                permissions: Some(mode),
                ..FileAttributes::empty()
            },
        )
        .await
        .map_err(|e| format!("Cannot create '{target}': {e}"))?;

    let result = async {
        let digest = race_cancel(cancel, copy_exact(source, output, size)).await?;
        let Some(old) = old else {
            let next = inspect(sftp, path).await?;
            if next.size != Some(size) {
                return Err(format!("Could not verify the size of '{path}'."));
            }
            return Ok((next, digest));
        };
        let staged = race_cancel(cancel, verify_replacement(sftp, path, &target, old, size)).await?;
        ensure_not_cancelled(cancel)?;
        // Once sent, a rename cannot be recalled. Wait for the server's answer.
        let replaced = sftp.posix_rename(target.as_str(), path).await.map_err(|error| {
            format!("Could not confirm replacement of '{path}': {error}. Verify the destination before retrying.")
        })?;
        if !replaced {
            return Err("This SFTP server lacks atomic replacement (posix-rename). Save under a new name.".into());
        }
        Ok((staged, digest))
    }.await;
    if old.is_some()
        && let Err(error) = &result
        && !matches!(
            tokio::time::timeout(Duration::from_secs(2), sftp.remove_file(target.as_str())).await,
            Ok(Ok(()))
        )
    {
        return Err(format!(
            "{error} Check for a leftover staging file at '{target}'."
        ));
    }
    result
}
