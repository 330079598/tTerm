//! Streaming SFTP downloads and uploads for the isolated MCP service.
//!
//! Transfers are capped at [`MAX_TRANSFER_BYTES`] and stream through a fixed
//! chunk buffer so a large file never sits in memory. Local paths must stay
//! inside the caller's allowlist, symlinks and directories are refused on both
//! sides, and downloads land through a temporary file that is only renamed
//! into place after the bytes are synced.

pub(super) mod commit;
mod common;
mod download;
mod upload;

use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

/// Largest file size either transfer direction will move.
pub const MAX_TRANSFER_BYTES: u64 = 50 * 1024 * 1024;
/// Streaming buffer size used for both local and remote transfers.
const TRANSFER_CHUNK_BYTES: usize = 64 * 1024;

/// Local and remote state captured between a transfer preview and its commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpTransferBaseline {
    /// Local file size, or None for a new download destination.
    pub local_size: Option<u64>,
    /// Whether the path existed when the baseline was taken.
    pub exists: bool,
    /// The file size in bytes, when it existed.
    pub size: Option<u64>,
    /// The modification time in Unix seconds, when reported.
    pub modified_at: Option<u64>,
}

/// Request fields shared by MCP download and upload operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpTransferRequest {
    /// The host identifier resolved through MCP's connection policy.
    pub host_id: String,
    /// The remote source or destination path.
    pub remote_path: String,
    /// The local destination or source path.
    pub local_path: String,
    /// Whether an existing destination may be replaced.
    pub overwrite: bool,
    /// The local root allowlist the local path must stay inside.
    pub allowed_local_paths: Vec<String>,
    /// The file state captured for approval, never supplied by a client.
    #[serde(skip)]
    pub baseline: Option<SftpTransferBaseline>,
}

/// Result of preparing a download before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpDownloadPrepare {
    /// The trimmed remote file path.
    pub remote_path: String,
    /// The local destination path.
    pub local_path: String,
    /// The remote file size in bytes.
    pub size_bytes: u64,
    /// The remote modification time in Unix seconds, when reported.
    pub remote_modified_at: Option<u64>,
    /// Whether the local destination already exists.
    pub local_exists: bool,
    /// Size of the previous local file, if present.
    pub local_size: Option<u64>,
}

/// Result of downloading one remote file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpDownloadOutcome {
    /// The downloaded remote path.
    pub remote_path: String,
    /// The local destination path.
    pub local_path: String,
    /// How many bytes were copied.
    pub bytes_transferred: u64,
    /// The lowercase SHA-256 hex digest of the copied bytes.
    pub sha256: String,
    /// Whether an existing local file was replaced.
    pub overwritten: bool,
}

/// Result of preparing an upload before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpUploadPrepare {
    /// The trimmed remote destination path.
    pub remote_path: String,
    /// The local source path.
    pub local_path: String,
    /// The local file size in bytes.
    pub size_bytes: u64,
    /// Whether the remote destination already exists.
    pub remote_exists: bool,
    /// Destination size at approval time.
    pub remote_size: Option<u64>,
    /// The remote modification time in Unix seconds, when reported.
    pub remote_modified_at: Option<u64>,
}

/// Result of uploading one local file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpUploadOutcome {
    /// The uploaded remote path.
    pub remote_path: String,
    /// The local source path.
    pub local_path: String,
    /// How many bytes were copied.
    pub bytes_transferred: u64,
    /// The lowercase SHA-256 hex digest of the copied bytes.
    pub sha256: String,
    /// Whether an existing remote file was replaced.
    pub overwritten: bool,
    /// The resulting remote modification time in Unix seconds, when reported.
    pub modified_at: Option<u64>,
}

pub(super) fn check_size_limit(path: &str, size: u64) -> Result<(), String> {
    if size > MAX_TRANSFER_BYTES {
        return Err(format!(
            "Refusing to transfer '{path}': size {size} bytes is above the {MAX_TRANSFER_BYTES} byte limit."
        ));
    }
    Ok(())
}

/// Inspects the remote source and local destination for a download preview.
pub(super) async fn prepare_download(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpDownloadPrepare, String> {
    download::prepare_download(sftp, request, cancel).await
}

/// Streams one remote file into a temporary local file and renames it into place.
pub(super) async fn download(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpDownloadOutcome, String> {
    download::download(sftp, request, cancel).await
}

/// Inspects the local source and remote destination for an upload preview.
pub(super) async fn prepare_upload(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpUploadPrepare, String> {
    upload::prepare_upload(sftp, request, cancel).await
}

/// Streams one local file to the remote and reports the resulting metadata.
pub(super) async fn upload(
    sftp: &SftpSession,
    request: &SftpTransferRequest,
    cancel: &mut watch::Receiver<bool>,
) -> Result<SftpUploadOutcome, String> {
    upload::upload(sftp, request, cancel).await
}
