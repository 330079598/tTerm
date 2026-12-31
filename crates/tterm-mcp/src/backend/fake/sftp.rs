//! SFTP behavior and configuration helpers for `FakeBackend`.

use tterm_core::mcp_sftp::write_types::SftpWriteBaseline;

use super::{FakeBackend, check_cancelled, lock};
use crate::backend::CancelToken;
use crate::tools::HostRef;
use crate::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use crate::tools::sftp_transfer::{
    SftpDownloadPrepareResult, SftpDownloadRequest, SftpDownloadResult, SftpUploadPrepareResult,
    SftpUploadRequest, SftpUploadResult,
};
use crate::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};

/// All SFTP results, errors and request records held by the fake backend.
pub(super) struct SftpFakeState {
    pub(super) local_transfers_enabled: bool,
    pub(super) list: Option<SftpListResult>,
    pub(super) stat: Option<SftpStatResult>,
    pub(super) read: Option<SftpReadResult>,
    pub(super) prepare_write: Option<SftpPrepareWriteResult>,
    pub(super) write: Option<SftpWriteResult>,
    pub(super) mkdir: Option<SftpMkdirResult>,
    pub(super) remove: Option<SftpRemoveResult>,
    pub(super) rename: Option<SftpRenameResult>,
    pub(super) write_error: Option<String>,
    pub(super) prepare_write_requests: Vec<SftpPrepareWriteRequest>,
    pub(super) write_requests: Vec<SftpWriteRequest>,
    pub(super) mkdir_requests: Vec<SftpMkdirRequest>,
    pub(super) remove_requests: Vec<SftpRemoveRequest>,
    pub(super) rename_requests: Vec<SftpRenameRequest>,
    pub(super) prepare_download: Option<SftpDownloadPrepareResult>,
    pub(super) download: Option<SftpDownloadResult>,
    pub(super) prepare_download_error: Option<String>,
    pub(super) download_error: Option<String>,
    pub(super) prepare_download_requests: Vec<SftpDownloadRequest>,
    pub(super) download_requests: Vec<SftpDownloadRequest>,
    pub(super) prepare_upload: Option<SftpUploadPrepareResult>,
    pub(super) upload: Option<SftpUploadResult>,
    pub(super) prepare_upload_error: Option<String>,
    pub(super) upload_error: Option<String>,
    pub(super) prepare_upload_requests: Vec<SftpUploadRequest>,
    pub(super) upload_requests: Vec<SftpUploadRequest>,
}

impl Default for SftpFakeState {
    fn default() -> Self {
        Self {
            local_transfers_enabled: true,
            list: None,
            stat: None,
            read: None,
            prepare_write: None,
            write: None,
            mkdir: None,
            remove: None,
            rename: None,
            write_error: None,
            prepare_write_requests: Vec::new(),
            write_requests: Vec::new(),
            mkdir_requests: Vec::new(),
            remove_requests: Vec::new(),
            rename_requests: Vec::new(),
            prepare_download: None,
            download: None,
            prepare_download_error: None,
            download_error: None,
            prepare_download_requests: Vec::new(),
            download_requests: Vec::new(),
            prepare_upload: None,
            upload: None,
            prepare_upload_error: None,
            upload_error: None,
            prepare_upload_requests: Vec::new(),
            upload_requests: Vec::new(),
        }
    }
}

impl FakeBackend {
    /// Sets whether `tools/list` advertises local file transfers.
    pub fn set_local_transfers_enabled(&self, enabled: bool) {
        lock(&self.inner.state).sftp.local_transfers_enabled = enabled;
    }

    /// Sets the directory returned by `sftp_list`.
    pub fn set_sftp_list_result(&self, result: SftpListResult) {
        lock(&self.inner.state).sftp.list = Some(result);
    }

    /// Sets the metadata returned by `sftp_stat`.
    pub fn set_sftp_stat_result(&self, result: SftpStatResult) {
        lock(&self.inner.state).sftp.stat = Some(result);
    }

    /// Sets the file content returned by `sftp_read`.
    pub fn set_sftp_read_result(&self, result: SftpReadResult) {
        lock(&self.inner.state).sftp.read = Some(result);
    }

    /// Sets the preview returned by `sftp_prepare_write`.
    pub fn set_sftp_prepare_write_result(&self, result: SftpPrepareWriteResult) {
        lock(&self.inner.state).sftp.prepare_write = Some(result);
    }

    /// Sets the result returned by `sftp_write`.
    pub fn set_sftp_write_result(&self, result: SftpWriteResult) {
        lock(&self.inner.state).sftp.write = Some(result);
    }

    /// Makes `sftp_write` fail with the given error.
    pub fn set_sftp_write_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp.write_error = error;
    }

    /// Sets the result returned by `sftp_mkdir`.
    pub fn set_sftp_mkdir_result(&self, result: SftpMkdirResult) {
        lock(&self.inner.state).sftp.mkdir = Some(result);
    }

    /// Sets the result returned by `sftp_remove`.
    pub fn set_sftp_remove_result(&self, result: SftpRemoveResult) {
        lock(&self.inner.state).sftp.remove = Some(result);
    }

    /// Sets the result returned by `sftp_rename`.
    pub fn set_sftp_rename_result(&self, result: SftpRenameResult) {
        lock(&self.inner.state).sftp.rename = Some(result);
    }

    /// Sets the preview returned by `sftp_prepare_download`.
    pub fn set_sftp_prepare_download_result(&self, result: SftpDownloadPrepareResult) {
        lock(&self.inner.state).sftp.prepare_download = Some(result);
    }

    /// Sets the result returned by `sftp_download`.
    pub fn set_sftp_download_result(&self, result: SftpDownloadResult) {
        lock(&self.inner.state).sftp.download = Some(result);
    }

    /// Makes `sftp_prepare_download` fail with the given error.
    pub fn set_sftp_prepare_download_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp.prepare_download_error = error;
    }

    /// Makes `sftp_download` fail with the given error.
    pub fn set_sftp_download_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp.download_error = error;
    }

    /// Sets the preview returned by `sftp_prepare_upload`.
    pub fn set_sftp_prepare_upload_result(&self, result: SftpUploadPrepareResult) {
        lock(&self.inner.state).sftp.prepare_upload = Some(result);
    }

    /// Sets the result returned by `sftp_upload`.
    pub fn set_sftp_upload_result(&self, result: SftpUploadResult) {
        lock(&self.inner.state).sftp.upload = Some(result);
    }

    /// Makes `sftp_prepare_upload` fail with the given error.
    pub fn set_sftp_prepare_upload_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp.prepare_upload_error = error;
    }

    /// Makes `sftp_upload` fail with the given error.
    pub fn set_sftp_upload_error(&self, error: Option<String>) {
        lock(&self.inner.state).sftp.upload_error = error;
    }

    /// The `sftp_prepare_write` requests recorded so far.
    pub fn sftp_prepare_write_requests(&self) -> Vec<SftpPrepareWriteRequest> {
        lock(&self.inner.state).sftp.prepare_write_requests.clone()
    }

    /// The `sftp_write` requests recorded so far.
    pub fn sftp_write_requests(&self) -> Vec<SftpWriteRequest> {
        lock(&self.inner.state).sftp.write_requests.clone()
    }

    /// The `sftp_mkdir` requests recorded so far.
    pub fn sftp_mkdir_requests(&self) -> Vec<SftpMkdirRequest> {
        lock(&self.inner.state).sftp.mkdir_requests.clone()
    }

    /// The `sftp_remove` requests recorded so far.
    pub fn sftp_remove_requests(&self) -> Vec<SftpRemoveRequest> {
        lock(&self.inner.state).sftp.remove_requests.clone()
    }

    /// The `sftp_rename` requests recorded so far.
    pub fn sftp_rename_requests(&self) -> Vec<SftpRenameRequest> {
        lock(&self.inner.state).sftp.rename_requests.clone()
    }

    /// The `sftp_prepare_download` requests recorded so far.
    pub fn sftp_prepare_download_requests(&self) -> Vec<SftpDownloadRequest> {
        lock(&self.inner.state)
            .sftp
            .prepare_download_requests
            .clone()
    }

    /// The `sftp_download` requests recorded so far.
    pub fn sftp_download_requests(&self) -> Vec<SftpDownloadRequest> {
        lock(&self.inner.state).sftp.download_requests.clone()
    }

    /// The `sftp_prepare_upload` requests recorded so far.
    pub fn sftp_prepare_upload_requests(&self) -> Vec<SftpUploadRequest> {
        lock(&self.inner.state).sftp.prepare_upload_requests.clone()
    }

    /// The `sftp_upload` requests recorded so far.
    pub fn sftp_upload_requests(&self) -> Vec<SftpUploadRequest> {
        lock(&self.inner.state).sftp.upload_requests.clone()
    }

    fn sftp_host_ref(&self, selector: &str) -> HostRef {
        let state = lock(&self.inner.state);
        let host = state
            .hosts
            .iter()
            .find(|host| host.summary.id == selector)
            .or_else(|| {
                state
                    .hosts
                    .iter()
                    .find(|host| host.summary.name == selector)
            });
        match host {
            Some(host) => HostRef {
                id: host.summary.id.clone(),
                name: host.summary.name.clone(),
            },
            None => HostRef {
                id: selector.to_string(),
                name: selector.to_string(),
            },
        }
    }

    pub(super) fn handle_sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
    ) -> Result<SftpListResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp.list.clone() {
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
        if let Some(result) = lock(&self.inner.state).sftp.stat.clone() {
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
        if let Some(result) = lock(&self.inner.state).sftp.read.clone() {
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
        state.sftp.prepare_write_requests.push(request.clone());
        if let Some(result) = state.sftp.prepare_write.clone() {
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
        state.sftp.write_requests.push(request.clone());
        if let Some(error) = state.sftp.write_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp.write.clone() {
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
        state.sftp.mkdir_requests.push(request.clone());
        if let Some(result) = state.sftp.mkdir.clone() {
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
        state.sftp.remove_requests.push(request.clone());
        if let Some(result) = state.sftp.remove.clone() {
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
        state.sftp.rename_requests.push(request.clone());
        if let Some(result) = state.sftp.rename.clone() {
            return Ok(result);
        }
        Ok(SftpRenameResult {
            source: request.source,
            destination: request.destination,
        })
    }

    pub(super) fn handle_sftp_prepare_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
    ) -> Result<SftpDownloadPrepareResult, String> {
        check_cancelled(&cancel)?;
        let host = self.sftp_host_ref(&request.host);
        let mut state = lock(&self.inner.state);
        state.sftp.prepare_download_requests.push(request.clone());
        if let Some(error) = state.sftp.prepare_download_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp.prepare_download.clone() {
            return Ok(result);
        }
        Ok(SftpDownloadPrepareResult {
            host,
            remote_path: request.remote_path,
            local_path: request.local_path,
            size_bytes: 0,
            remote_modified_at: None,
            local_exists: false,
            local_size: None,
        })
    }

    pub(super) fn handle_sftp_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
    ) -> Result<SftpDownloadResult, String> {
        check_cancelled(&cancel)?;
        let host = self.sftp_host_ref(&request.host);
        let mut state = lock(&self.inner.state);
        state.sftp.download_requests.push(request.clone());
        if let Some(error) = state.sftp.download_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp.download.clone() {
            return Ok(result);
        }
        Ok(SftpDownloadResult {
            host,
            remote_path: request.remote_path,
            local_path: request.local_path,
            bytes_transferred: 0,
            sha256: String::new(),
            overwritten: false,
        })
    }

    pub(super) fn handle_sftp_prepare_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
    ) -> Result<SftpUploadPrepareResult, String> {
        check_cancelled(&cancel)?;
        let host = self.sftp_host_ref(&request.host);
        let mut state = lock(&self.inner.state);
        state.sftp.prepare_upload_requests.push(request.clone());
        if let Some(error) = state.sftp.prepare_upload_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp.prepare_upload.clone() {
            return Ok(result);
        }
        Ok(SftpUploadPrepareResult {
            remote_size: None,
            host,
            local_path: request.local_path,
            remote_path: request.remote_path,
            size_bytes: 0,
            remote_exists: false,
            remote_modified_at: None,
        })
    }

    pub(super) fn handle_sftp_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
    ) -> Result<SftpUploadResult, String> {
        check_cancelled(&cancel)?;
        let host = self.sftp_host_ref(&request.host);
        let mut state = lock(&self.inner.state);
        state.sftp.upload_requests.push(request.clone());
        if let Some(error) = state.sftp.upload_error.clone() {
            return Err(error);
        }
        if let Some(result) = state.sftp.upload.clone() {
            return Ok(result);
        }
        Ok(SftpUploadResult {
            host,
            local_path: request.local_path,
            remote_path: request.remote_path,
            bytes_transferred: 0,
            sha256: String::new(),
            overwritten: false,
            modified_at: None,
        })
    }
}
