//! Streaming upload protocol operations for MCP.

use super::super::race_cancel;
use super::common::{
    ensure_not_cancelled, hex_digest, inspect_local_source, inspect_remote_upload_target,
    lstat_or_none, modified_at, open_remote_for_upload, required_remote_path,
};
use super::{
    MAX_TRANSFER_BYTES, SftpTransferRequest, SftpUploadOutcome, SftpUploadPrepare,
    TRANSFER_CHUNK_BYTES, check_size_limit,
};
use crate::mcp::local_paths::validate_local_upload_source;
use crate::sftp::internal::connection::map_sftp_error;
use russh_sftp::client::SftpSession;
use russh_sftp::client::fs::File as SftpFile;
use sha2::{Digest, Sha256};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

async fn copy_local_to_remote(
    local: &mut File,
    remote: &mut SftpFile,
    local_path: &str,
    remote_path: &str,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(u64, String), String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; TRANSFER_CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let read = race_cancel(cancel, async {
            local
                .read(&mut buffer)
                .await
                .map_err(|error| format!("Failed to read local file '{local_path}': {error}"))
        })
        .await?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_TRANSFER_BYTES {
            return Err(format!(
                "Refusing to upload '{local_path}': the local file grew above the {MAX_TRANSFER_BYTES} byte limit."
            ));
        }
        digest.update(&buffer[..read]);
        race_cancel(cancel, async {
            remote
                .write_all(&buffer[..read])
                .await
                .map_err(|error| format!("Failed to write remote file '{remote_path}': {error}"))
        })
        .await?;
    }
    Ok((total, hex_digest(digest)))
}

/// Inspects the local source and remote destination for an upload preview.
pub(super) async fn prepare_upload(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpUploadPrepare, String> {
    ensure_not_cancelled(cancel)?;
    let remote_path = required_remote_path(&request.remote_path, "sftp_upload")?;
    let local_path = request.local_path.trim().to_string();
    let local = validate_local_upload_source(&request.local_path, &request.allowed_local_paths)?;
    let size_bytes = inspect_local_source(&local, &local_path).await?;
    let remote =
        inspect_remote_upload_target(sftp, &remote_path, request.overwrite, cancel).await?;
    Ok(SftpUploadPrepare {
        remote_path,
        local_path,
        size_bytes,
        remote_exists: remote.is_some(),
        remote_modified_at: remote.as_ref().and_then(modified_at),
    })
}

/// Streams one local file to the remote and reports the resulting metadata.
pub(super) async fn upload(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpUploadOutcome, String> {
    ensure_not_cancelled(cancel)?;
    let remote_path = required_remote_path(&request.remote_path, "sftp_upload")?;
    let local_path = request.local_path.trim().to_string();
    let local = validate_local_upload_source(&request.local_path, &request.allowed_local_paths)?;
    inspect_local_source(&local, &local_path).await?;
    let remote_metadata =
        inspect_remote_upload_target(sftp, &remote_path, request.overwrite, cancel).await?;
    let create_new = remote_metadata.is_none();

    let mut local_file = fs::File::open(&local)
        .await
        .map_err(|error| format!("Failed to open local file '{local_path}': {error}"))?;
    let opened_size = local_file
        .metadata()
        .await
        .map_err(|error| format!("Failed to inspect local file '{local_path}': {error}"))?
        .len();
    check_size_limit(&local_path, opened_size)?;
    let mut remote_file = open_remote_for_upload(sftp, &remote_path, create_new, cancel).await?;

    let (bytes_transferred, sha256) = match copy_local_to_remote(
        &mut local_file,
        &mut remote_file,
        &local_path,
        &remote_path,
        cancel,
    )
    .await
    {
        Ok(values) => values,
        Err(error) => {
            let _ = race_cancel(cancel, async {
                remote_file.close().await.map_err(|error| error.to_string())
            })
            .await;
            return Err(error);
        }
    };
    race_cancel(cancel, async {
        remote_file
            .flush()
            .await
            .map_err(|error| format!("Failed to flush remote file '{remote_path}': {error}"))
    })
    .await?;
    race_cancel(cancel, async {
        remote_file.sync_all().await.map_err(map_sftp_error)
    })
    .await?;
    race_cancel(cancel, async {
        remote_file
            .close()
            .await
            .map_err(|error| format!("Failed to close remote file '{remote_path}': {error}"))
    })
    .await?;
    let next = race_cancel(cancel, lstat_or_none(sftp, &remote_path))
        .await?
        .ok_or_else(|| format!("Remote file '{remote_path}' disappeared after uploading."))?;
    Ok(SftpUploadOutcome {
        remote_path,
        local_path,
        bytes_transferred,
        sha256,
        overwritten: !create_new,
        modified_at: modified_at(&next),
    })
}
