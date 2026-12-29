//! SFTP behavior and configuration helpers for `FakeBackend`.

use tterm_core::mcp_sftp::write_types::SftpWriteBaseline;

use super::{FakeBackend, check_cancelled, lock};
use crate::backend::CancelToken;
use crate::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use crate::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};

impl FakeBackend {
    /// Sets the directory returned by `sftp_list`.
    pub fn set_sftp_list_result(&self, result: SftpListResult) {
        lock(&self.inner.state).sftp_list = Some(result);
    }

    /// Sets the metadata returned by `sftp_stat`.
    pub fn set_sftp_stat_result(&self, result: SftpStatResult) {
        lock(&self.inner.state).sftp_stat = Some(result);
    }

    /// Sets the file content returned by `sftp_read`.
    pub fn set_sftp_read_result(&self, result: SftpReadResult) {
        lock(&self.inner.state).sftp_read = Some(result);
    }

    /// Sets the preview returned by `sftp_prepare_write`.
    pub fn set_sftp_prepare_write_result(&self, result: SftpPrepareWriteResult) {
        lock(&self.inner.state).sftp_prepare_write = Some(result);
    }

    /// Sets the result returned by `sftp_write`.
    pub fn set_sftp_write_result(&self, result: SftpWriteResult) {
        lock(&self.inner.state).sftp_write = Some(result);
    }

    /// Makes `sftp_write` fail with the given error.
    pub fn set_sftp_write_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp_write_error = error;
    }

    /// Sets the result returned by `sftp_mkdir`.
    pub fn set_sftp_mkdir_result(&self, result: SftpMkdirResult) {
        lock(&self.inner.state).sftp_mkdir = Some(result);
    }

    /// Sets the result returned by `sftp_remove`.
    pub fn set_sftp_remove_result(&self, result: SftpRemoveResult) {
        lock(&self.inner.state).sftp_remove = Some(result);
    }

    /// Sets the result returned by `sftp_rename`.
    pub fn set_sftp_rename_result(&self, result: SftpRenameResult) {
        lock(&self.inner.state).sftp_rename = Some(result);
    }

    /// The `sftp_prepare_write` requests recorded so far.
    pub fn sftp_prepare_write_requests(&self) -> Vec<SftpPrepareWriteRequest> {
        lock(&self.inner.state).sftp_prepare_write_requests.clone()
    }

    /// The `sftp_write` requests recorded so far.
    pub fn sftp_write_requests(&self) -> Vec<SftpWriteRequest> {
        lock(&self.inner.state).sftp_write_requests.clone()
    }

    /// The `sftp_mkdir` requests recorded so far.
    pub fn sftp_mkdir_requests(&self) -> Vec<SftpMkdirRequest> {
        lock(&self.inner.state).sftp_mkdir_requests.clone()
    }

    /// The `sftp_remove` requests recorded so far.
    pub fn sftp_remove_requests(&self) -> Vec<SftpRemoveRequest> {
        lock(&self.inner.state).sftp_remove_requests.clone()
    }

    /// The `sftp_rename` requests recorded so far.
    pub fn sftp_rename_requests(&self) -> Vec<SftpRenameRequest> {
        lock(&self.inner.state).sftp_rename_requests.clone()
    }

    pub(super) fn handle_sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
    ) -> Result<SftpListResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_list.clone() {
            return Ok(result);
        }
        Ok(SftpListResult {
            path: request.path,
            entries: Vec::new(),
            truncated: false,
        })
    }

    pub(super) fn handle_sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
    ) -> Result<SftpStatResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_stat.clone() {
            return Ok(result);
        }
        Ok(SftpStatResult {
            path: request.path,
            exists: false,
            kind: None,
            size: None,
            permissions: None,
            modified_at: None,
            symlink_target: None,
        })
    }

    pub(super) fn handle_sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
    ) -> Result<SftpReadResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_read.clone() {
            return Ok(result);
        }
        Ok(SftpReadResult {
            path: request.path,
            offset: request.offset,
            text: String::new(),
            bytes_read: 0,
            truncated: false,
        })
    }

    pub(super) fn handle_sftp_prepare_write(
        &self,
        request: SftpPrepareWriteRequest,
        cancel: CancelToken,
    ) -> Result<SftpPrepareWriteResult, String> {
        check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.sftp_prepare_write_requests.push(request.clone());
        if let Some(result) = state.sftp_prepare_write.clone() {
            return Ok(result);
        }
        Ok(SftpPrepareWriteResult {
            path: request.path,
            baseline: SftpWriteBaseline {
                exists: false,
                size: 0,
                modified_at: None,
            },
            previous_text: None,
        })
    }

    pub(super) fn handle_sftp_write(
        &self,
        request: SftpWriteRequest,
        cancel: CancelToken,
    ) -> Result<SftpWriteResult, String> {
        check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.sftp_write_requests.push(request.clone());
        if let Some(error) = state.sftp_write_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp_write.clone() {
            return Ok(result);
        }
        let size = request.content.len() as u64;
        Ok(SftpWriteResult {
            path: request.path,
            bytes_written: size,
            created: !request.baseline.exists,
            size,
            modified_at: None,
        })
    }

    pub(super) fn handle_sftp_mkdir(
        &self,
        request: SftpMkdirRequest,
        cancel: CancelToken,
    ) -> Result<SftpMkdirResult, String> {
        check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.sftp_mkdir_requests.push(request.clone());
        if let Some(result) = state.sftp_mkdir.clone() {
            return Ok(result);
        }
        Ok(SftpMkdirResult { path: request.path })
    }

    pub(super) fn handle_sftp_remove(
        &self,
        request: SftpRemoveRequest,
        cancel: CancelToken,
    ) -> Result<SftpRemoveResult, String> {
        check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.sftp_remove_requests.push(request.clone());
        if let Some(result) = state.sftp_remove.clone() {
            return Ok(result);
        }
        Ok(SftpRemoveResult { path: request.path })
    }

    pub(super) fn handle_sftp_rename(
        &self,
        request: SftpRenameRequest,
        cancel: CancelToken,
    ) -> Result<SftpRenameResult, String> {
        check_cancelled(&cancel)?;
        let mut state = lock(&self.inner.state);
        state.sftp_rename_requests.push(request.clone());
        if let Some(result) = state.sftp_rename.clone() {
            return Ok(result);
        }
        Ok(SftpRenameResult {
            source: request.source,
            destination: request.destination,
        })
    }
}
