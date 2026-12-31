//! Service methods that run the MCP SFTP transfers on the isolated pool.

use super::transfer::{
    SftpDownloadOutcome, SftpDownloadPrepare, SftpTransferRequest, SftpUploadOutcome,
    SftpUploadPrepare,
};
use super::{McpSftpService, close_session};
use crate::mcp::SftpTransferDirection;
use crate::mcp::local_paths::{validate_local_download_target, validate_local_upload_source};
use tokio::sync::watch;

/// Reject paths outside the allowlist before resolving credentials or opening SSH.
/// Transfer operations repeat validation because the filesystem can change.
pub(super) async fn check_local_access(
    request: &SftpTransferRequest,
    direction: SftpTransferDirection,
) -> Result<(), String> {
    let request = request.clone();
    crate::core::blocking::run_blocking(move || {
        let roots = &request.allowed_local_paths;
        let path = &request.local_path;
        match direction {
            SftpTransferDirection::Download => {
                validate_local_download_target(path, roots, request.overwrite)?;
            }
            SftpTransferDirection::Upload => {
                validate_local_upload_source(path, roots)?;
            }
        }
        Ok(())
    })
    .await
}

impl McpSftpService {
    /// Inspects a download source and local target before approval.
    pub async fn prepare_download(
        &self,
        request: &SftpTransferRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpDownloadPrepare, String> {
        let mut cancel = cancel;
        super::race_cancel(
            &mut cancel,
            check_local_access(request, SftpTransferDirection::Download),
        )
        .await?;
        let sftp = self.open_session(&request.host_id, &mut cancel).await?;
        let result = super::transfer::prepare_download(sftp.as_ref(), request, &mut cancel).await;
        close_session(&sftp).await;
        result
    }

    /// Streams one remote file into the allowlisted local destination.
    pub async fn download(
        &self,
        request: &SftpTransferRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpDownloadOutcome, String> {
        let mut cancel = cancel;
        super::race_cancel(
            &mut cancel,
            check_local_access(request, SftpTransferDirection::Download),
        )
        .await?;
        let sftp = self.open_session(&request.host_id, &mut cancel).await?;
        let result = super::transfer::download(sftp.as_ref(), request, &mut cancel).await;
        close_session(&sftp).await;
        result
    }

    /// Inspects a local upload source and remote destination before approval.
    pub async fn prepare_upload(
        &self,
        request: &SftpTransferRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpUploadPrepare, String> {
        let mut cancel = cancel;
        super::race_cancel(
            &mut cancel,
            check_local_access(request, SftpTransferDirection::Upload),
        )
        .await?;
        let sftp = self.open_session(&request.host_id, &mut cancel).await?;
        let result = super::transfer::prepare_upload(sftp.as_ref(), request, &mut cancel).await;
        close_session(&sftp).await;
        result
    }

    /// Streams one local file to the remote destination.
    pub async fn upload(
        &self,
        request: &SftpTransferRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpUploadOutcome, String> {
        let mut cancel = cancel;
        super::race_cancel(
            &mut cancel,
            check_local_access(request, SftpTransferDirection::Upload),
        )
        .await?;
        let sftp = self.open_session(&request.host_id, &mut cancel).await?;
        let result = super::transfer::upload(sftp.as_ref(), request, &mut cancel).await;
        close_session(&sftp).await;
        result
    }
}
