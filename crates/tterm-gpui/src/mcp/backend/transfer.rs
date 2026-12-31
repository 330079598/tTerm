//! The GPUI backend's SFTP download and upload methods on the isolated MCP
//! service.

use tterm_core::mcp_sftp::transfer::SftpTransferRequest;
use tterm_mcp::backend::{CancelToken, ConnectionInfo};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::sftp_transfer::{
    SftpDownloadPrepareResult, SftpDownloadRequest, SftpDownloadResult, SftpUploadPrepareResult,
    SftpUploadRequest, SftpUploadResult,
};

use super::super::catalog::{Catalog, require_host_tool};
use super::GpuiMcpBackend;

fn resolve_transfer_host(
    catalog: &Catalog,
    connection: &ConnectionInfo,
    host_id: &str,
    tool: &str,
) -> Result<HostRef, String> {
    let host = require_host_tool(catalog, connection, host_id, tool)?;
    Ok(HostRef {
        id: host.id,
        name: host.name,
    })
}

impl GpuiMcpBackend {
    pub(super) async fn prepare_sftp_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpDownloadPrepareResult, String> {
        let catalog = self.load_catalog().await?;
        let host = resolve_transfer_host(
            &catalog,
            connection,
            &request.host,
            tterm_core::mcp::TOOL_SFTP_DOWNLOAD,
        )?;
        let transfer = SftpTransferRequest {
            baseline: None,
            host_id: host.id.clone(),
            remote_path: request.remote_path,
            local_path: request.local_path,
            overwrite: request.overwrite,
            allowed_local_paths: catalog.settings.allowed_local_paths.clone(),
        };
        let outcome = self
            .sftp
            .prepare_download(&transfer, cancel.watch_receiver())
            .await?;
        Ok(SftpDownloadPrepareResult {
            host,
            remote_path: outcome.remote_path,
            local_path: outcome.local_path,
            size_bytes: outcome.size_bytes,
            remote_modified_at: outcome.remote_modified_at,
            local_exists: outcome.local_exists,
            local_size: outcome.local_size,
        })
    }

    pub(super) async fn commit_sftp_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpDownloadResult, String> {
        let catalog = self.load_catalog().await?;
        let host = resolve_transfer_host(
            &catalog,
            connection,
            &request.host,
            tterm_core::mcp::TOOL_SFTP_DOWNLOAD,
        )?;
        let transfer = SftpTransferRequest {
            baseline: request.baseline,
            host_id: host.id.clone(),
            remote_path: request.remote_path,
            local_path: request.local_path,
            overwrite: request.overwrite,
            allowed_local_paths: catalog.settings.allowed_local_paths.clone(),
        };
        let outcome = self
            .sftp
            .download(&transfer, cancel.watch_receiver())
            .await?;
        Ok(SftpDownloadResult {
            host,
            remote_path: outcome.remote_path,
            local_path: outcome.local_path,
            bytes_transferred: outcome.bytes_transferred,
            sha256: outcome.sha256,
            overwritten: outcome.overwritten,
        })
    }

    pub(super) async fn prepare_sftp_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpUploadPrepareResult, String> {
        let catalog = self.load_catalog().await?;
        let host = resolve_transfer_host(
            &catalog,
            connection,
            &request.host,
            tterm_core::mcp::TOOL_SFTP_UPLOAD,
        )?;
        let transfer = SftpTransferRequest {
            baseline: None,
            host_id: host.id.clone(),
            remote_path: request.remote_path,
            local_path: request.local_path,
            overwrite: request.overwrite,
            allowed_local_paths: catalog.settings.allowed_local_paths.clone(),
        };
        let outcome = self
            .sftp
            .prepare_upload(&transfer, cancel.watch_receiver())
            .await?;
        Ok(SftpUploadPrepareResult {
            host,
            local_path: outcome.local_path,
            remote_path: outcome.remote_path,
            size_bytes: outcome.size_bytes,
            remote_exists: outcome.remote_exists,
            remote_size: outcome.remote_size,
            remote_modified_at: outcome.remote_modified_at,
        })
    }

    pub(super) async fn commit_sftp_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpUploadResult, String> {
        let catalog = self.load_catalog().await?;
        let host = resolve_transfer_host(
            &catalog,
            connection,
            &request.host,
            tterm_core::mcp::TOOL_SFTP_UPLOAD,
        )?;
        let transfer = SftpTransferRequest {
            baseline: request.baseline,
            host_id: host.id.clone(),
            remote_path: request.remote_path,
            local_path: request.local_path,
            overwrite: request.overwrite,
            allowed_local_paths: catalog.settings.allowed_local_paths.clone(),
        };
        let outcome = self.sftp.upload(&transfer, cancel.watch_receiver()).await?;
        Ok(SftpUploadResult {
            host,
            local_path: outcome.local_path,
            remote_path: outcome.remote_path,
            bytes_transferred: outcome.bytes_transferred,
            sha256: outcome.sha256,
            overwritten: outcome.overwritten,
            modified_at: outcome.modified_at,
        })
    }
}
