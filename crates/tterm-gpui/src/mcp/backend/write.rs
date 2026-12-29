//! The GPUI backend's SFTP write methods on the isolated MCP service.

use tterm_core::mcp_sftp::write_types::SftpWriteInput;
use tterm_mcp::backend::CancelToken;
use tterm_mcp::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};

use super::super::mapping::{
    map_sftp_mkdir, map_sftp_prepare_write, map_sftp_remove, map_sftp_rename, map_sftp_write,
};
use super::GpuiMcpBackend;

impl GpuiMcpBackend {
    pub(super) async fn prepare_sftp_write(
        &self,
        request: SftpPrepareWriteRequest,
        cancel: CancelToken,
    ) -> Result<SftpPrepareWriteResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .prepare_write(
                &request.host_id,
                &request.path,
                request.create_only,
                request.expected_mtime,
                cancel.watch_receiver(),
            )
            .await?;
        Ok(map_sftp_prepare_write(outcome))
    }

    pub(super) async fn commit_sftp_write(
        &self,
        request: SftpWriteRequest,
        cancel: CancelToken,
    ) -> Result<SftpWriteResult, String> {
        let _ = self.load_catalog().await?;
        let input = SftpWriteInput {
            path: request.path,
            content: request.content,
            create_only: request.create_only,
            expected_mtime: request.expected_mtime,
            baseline: request.baseline,
        };
        let outcome = self
            .sftp
            .write(&request.host_id, input, cancel.watch_receiver())
            .await?;
        Ok(map_sftp_write(outcome))
    }

    pub(super) async fn create_sftp_directory(
        &self,
        request: SftpMkdirRequest,
        cancel: CancelToken,
    ) -> Result<SftpMkdirResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .mkdir(&request.host_id, &request.path, cancel.watch_receiver())
            .await?;
        Ok(map_sftp_mkdir(outcome))
    }

    pub(super) async fn remove_sftp_path(
        &self,
        request: SftpRemoveRequest,
        cancel: CancelToken,
    ) -> Result<SftpRemoveResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .remove(&request.host_id, &request.path, cancel.watch_receiver())
            .await?;
        Ok(map_sftp_remove(outcome))
    }

    pub(super) async fn rename_sftp_path(
        &self,
        request: SftpRenameRequest,
        cancel: CancelToken,
    ) -> Result<SftpRenameResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .rename(
                &request.host_id,
                &request.source,
                &request.destination,
                cancel.watch_receiver(),
            )
            .await?;
        Ok(map_sftp_rename(outcome))
    }
}
