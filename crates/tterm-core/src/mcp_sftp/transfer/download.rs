//! Streaming download protocol operations for MCP.

use super::super::race_cancel;
use super::common::{
    create_temp_file, ensure_not_cancelled, hex_digest, inspect_remote_download, local_target_size,
    remove_temp_file, replace_local_target, required_remote_path,
};
use super::{
    MAX_TRANSFER_BYTES, SftpDownloadOutcome, SftpDownloadPrepare, SftpTransferBaseline,
    SftpTransferRequest, TRANSFER_CHUNK_BYTES, check_size_limit,
};
use crate::mcp::local_paths::validate_local_download_target;
use russh_sftp::client::SftpSession;
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

async fn copy_remote_to_temp<R>(
    reader: &mut R,
    local: &mut File,
    remote_path: &str,
    temp_path: &Path,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(u64, String), String>
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; TRANSFER_CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let read = race_cancel(cancel, async {
            reader
                .read(&mut buffer)
                .await
                .map_err(|error| format!("Failed to read remote file '{remote_path}': {error}"))
        })
        .await?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > MAX_TRANSFER_BYTES {
            return Err(format!(
                "Refusing to download '{remote_path}': the remote file grew above the {MAX_TRANSFER_BYTES} byte limit."
            ));
        }
        digest.update(&buffer[..read]);
        race_cancel(cancel, async {
            local.write_all(&buffer[..read]).await.map_err(|error| {
                format!(
                    "Failed to write temporary download file '{}': {error}",
                    temp_path.display()
                )
            })
        })
        .await?;
    }
    Ok((total, hex_digest(digest)))
}

/// Inspects the remote source and local destination for a download preview.
pub(super) async fn prepare_download(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpDownloadPrepare, String> {
    ensure_not_cancelled(cancel)?;
    let remote_path = required_remote_path(&request.remote_path, "sftp_download")?;
    let local_path = request.local_path.trim().to_string();
    let validated = validate_local_download_target(
        &request.local_path,
        &request.allowed_local_paths,
        request.overwrite,
    )?;
    let metadata = inspect_remote_download(sftp, &remote_path, cancel).await?;
    let size_bytes = metadata
        .size
        .ok_or("Cannot verify the size of the remote download source.")?;
    check_size_limit(&remote_path, size_bytes)?;
    Ok(SftpDownloadPrepare {
        remote_path,
        local_path,
        size_bytes,
        remote_modified_at: super::common::modified_at(&metadata),
        local_exists: validated.exists,
        local_size: validated.existing_size,
    })
}

/// Streams one remote file into a temporary local file and renames it into place.
pub(super) async fn download(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpDownloadOutcome, String> {
    ensure_not_cancelled(cancel)?;
    let remote_path = required_remote_path(&request.remote_path, "sftp_download")?;
    let local_path = request.local_path.trim().to_string();
    let validated = validate_local_download_target(
        &request.local_path,
        &request.allowed_local_paths,
        request.overwrite,
    )?;
    let metadata = inspect_remote_download(sftp, &remote_path, cancel).await?;
    let size_bytes = metadata
        .size
        .ok_or("Cannot verify the size of the remote download source.")?;
    check_size_limit(&remote_path, size_bytes)?;

    let current = SftpTransferBaseline {
        exists: true,
        size: Some(size_bytes),
        modified_at: super::common::modified_at(&metadata),
        local_size: validated.existing_size,
    };
    if request
        .baseline
        .as_ref()
        .is_some_and(|baseline| *baseline != current)
    {
        return Err(
            "The download source or destination changed after approval. Inspect it and try again."
                .into(),
        );
    }

    let mut remote_file = race_cancel(cancel, async {
        sftp.open(&remote_path)
            .await
            .map_err(|error| format!("Failed to open remote file '{remote_path}': {error}"))
    })
    .await?;
    let (temp_path, mut temp_file) = create_temp_file(&validated.parent_dir).await?;

    let copy_result = copy_remote_to_temp(
        &mut remote_file,
        &mut temp_file,
        &remote_path,
        &temp_path,
        cancel,
    )
    .await;
    let sync_result = if copy_result.is_ok() {
        race_cancel(cancel, async {
            temp_file.sync_all().await.map_err(|error| {
                format!(
                    "Failed to sync temporary download file '{}': {error}",
                    temp_path.display()
                )
            })
        })
        .await
    } else {
        Ok(())
    };
    let _ = race_cancel(cancel, async {
        remote_file.close().await.map_err(|error| error.to_string())
    })
    .await;
    drop(temp_file);

    let (bytes_transferred, sha256) = match (copy_result, sync_result) {
        (Ok(values), Ok(())) => values,
        (Err(error), _) | (Ok(_), Err(error)) => {
            remove_temp_file(&temp_path).await;
            return Err(error);
        }
    };

    let target_result = async {
        ensure_not_cancelled(cancel)?;
        if bytes_transferred != size_bytes {
            return Err("The download size changed during transfer. Retry the download.".into());
        }
        let target_size = local_target_size(&local_path, &validated.target_path).await?;
        if target_size != validated.existing_size {
            return Err(
                "The local destination changed during transfer. Inspect it and try again.".into(),
            );
        }
        ensure_not_cancelled(cancel)?;
        replace_local_target(&temp_path, &validated.target_path, &local_path).await?;
        Ok(validated.exists)
    }
    .await;
    let overwritten = match target_result {
        Ok(existed) => existed,
        Err(error) => {
            remove_temp_file(&temp_path).await;
            return Err(error);
        }
    };
    Ok(SftpDownloadOutcome {
        remote_path,
        local_path,
        bytes_transferred,
        sha256,
        overwritten,
    })
}
