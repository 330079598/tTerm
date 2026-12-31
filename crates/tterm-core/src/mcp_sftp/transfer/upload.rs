//! Streaming upload protocol operations for MCP.

use super::common::{
    ensure_not_cancelled, inspect_local_source, inspect_remote_upload_target, modified_at,
    required_remote_path,
};
use super::{
    SftpTransferBaseline, SftpTransferRequest, SftpUploadOutcome, SftpUploadPrepare,
    check_size_limit,
};
use crate::mcp::local_paths::validate_local_upload_source;
use russh_sftp::client::SftpSession;
use tokio::fs;
use tokio::sync::watch;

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
        remote_size: remote.as_ref().and_then(|m| m.size),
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
    let local_file = fs::File::open(&local)
        .await
        .map_err(|error| format!("Failed to open local file '{local_path}': {error}"))?;
    let opened_size = local_file
        .metadata()
        .await
        .map_err(|error| format!("Failed to inspect local file '{local_path}': {error}"))?
        .len();
    check_size_limit(&local_path, opened_size)?;
    let current = SftpTransferBaseline {
        local_size: Some(opened_size),
        exists: !create_new,
        size: remote_metadata.as_ref().and_then(|m| m.size),
        modified_at: remote_metadata.as_ref().and_then(modified_at),
    };
    if request
        .baseline
        .as_ref()
        .is_some_and(|baseline| *baseline != current)
    {
        return Err(
            "The upload source or destination changed after approval. Inspect it and try again."
                .into(),
        );
    }

    let (next, sha256) = super::commit::write_remote(
        sftp,
        &remote_path,
        remote_metadata.as_ref(),
        local_file,
        opened_size,
        cancel,
    )
    .await?;
    let bytes_transferred = opened_size;
    Ok(SftpUploadOutcome {
        remote_path,
        local_path,
        bytes_transferred,
        sha256,
        overwritten: !create_new,
        modified_at: modified_at(&next),
    })
}
