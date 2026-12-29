//! Service methods that run the MCP SFTP write operations on the isolated pool.

use super::write;
use super::write_types::{
    SftpMkdirOutcome, SftpPrepareWriteOutcome, SftpRemoveOutcome, SftpRenameOutcome,
    SftpWriteInput, SftpWriteOutcome,
};
use super::{McpSftpService, close_session, race_cancel};
use tokio::sync::watch;

impl McpSftpService {
    /// Inspects a write target and reads its text for the approval preview.
    pub async fn prepare_write(
        &self,
        host_id: &str,
        path: &str,
        create_only: bool,
        expected_mtime: Option<u64>,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpPrepareWriteOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(
            &mut cancel,
            write::prepare_write(sftp.as_ref(), path, create_only, expected_mtime),
        )
        .await;
        close_session(&sftp).await;
        result
    }

    /// Writes one text file after re-checking the preview baseline.
    pub async fn write(
        &self,
        host_id: &str,
        input: SftpWriteInput,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpWriteOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(&mut cancel, write::write(sftp.as_ref(), input)).await;
        close_session(&sftp).await;
        result
    }

    /// Creates one remote directory.
    pub async fn mkdir(
        &self,
        host_id: &str,
        path: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpMkdirOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(&mut cancel, write::mkdir(sftp.as_ref(), path)).await;
        close_session(&sftp).await;
        result
    }

    /// Removes one remote file or empty directory.
    pub async fn remove(
        &self,
        host_id: &str,
        path: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpRemoveOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(&mut cancel, write::remove(sftp.as_ref(), path)).await;
        close_session(&sftp).await;
        result
    }

    /// Renames or moves one remote path.
    pub async fn rename(
        &self,
        host_id: &str,
        source: &str,
        destination: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<SftpRenameOutcome, String> {
        let mut cancel = cancel;
        let sftp = self.open_session(host_id, &mut cancel).await?;
        let result = race_cancel(
            &mut cancel,
            write::rename(sftp.as_ref(), source, destination),
        )
        .await;
        close_session(&sftp).await;
        result
    }
}
