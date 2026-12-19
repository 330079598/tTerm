//! How the drawer's create, rename, delete, chmod and transfer requests
//! reach the server.
//!
//! The drawer's controller never calls a service directly. It sends one
//! request through [`SftpOperations`], whose live set delegates to the same
//! services the Tauri commands call, and whose tests replace with an
//! in-memory answer, the way [`super::loader`] does for listings. Searches,
//! archives, external editors and remote-file edits go through
//! [`extra::SftpExtraOperations`] in the same way.
//!
//! The requests and the operation sets live here and in [`extra`]; the live
//! wiring of each set lives in `live` and `extra_live`, one function per
//! operation.

pub mod extra;
mod extra_live;
mod live;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use extra::SftpExtraOperations;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::services::AppServices;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::api::delete::{
    DeleteBatchStartResult, DeleteEntryRequest, DeleteOptions, DeletePreviewResult,
};

/// The message an injected, server-less operation set fails with.
pub const SFTP_OPERATIONS_UNAVAILABLE: &str = "SFTP operations are not available";

/// One new-folder request from a drawer.
#[derive(Debug, Clone)]
pub struct SftpCreateDirectoryRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The full remote path of the folder to create.
    pub path: String,
}

/// One rename request from a drawer.
#[derive(Debug, Clone)]
pub struct SftpRenameRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The path the entry has now.
    pub old_path: String,
    /// The path the entry should have afterwards.
    pub new_path: String,
}

/// One deletion pre-scan, which decides whether the tree is large enough to
/// offer a remote command.
#[derive(Debug, Clone)]
pub struct SftpDeletePreviewRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The selected entries, as the confirmation received them.
    pub entries: Vec<DeleteEntryRequest>,
}

/// One deletion batch.
#[derive(Debug, Clone)]
pub struct SftpDeleteBatchRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The selected entries to remove.
    pub entries: Vec<DeleteEntryRequest>,
    /// Whether the batch deletes over SFTP or runs a remote command.
    pub options: DeleteOptions,
}

/// One permission change for one or more entries.
#[derive(Debug, Clone)]
pub struct SftpSetPermissionsRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The paths whose mode changes, in one round trip.
    pub paths: Vec<String>,
    /// The permission bits to set.
    pub mode: u32,
}

/// One upload pre-flight: which destination files already exist.
#[derive(Debug, Clone)]
pub struct SftpCheckUploadConflictsRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The local files and folders the upload would send.
    pub local_paths: Vec<String>,
    /// The remote directory they would land in.
    pub remote_base_path: String,
}

/// One upload batch into a remote directory.
#[derive(Debug, Clone)]
pub struct SftpUploadPathsRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The local files and folders to send.
    pub local_paths: Vec<String>,
    /// The remote directory they land in.
    pub remote_base_path: String,
    /// The transfer id to report under, reused when a retried batch runs.
    /// `None` asks the service for a new id.
    pub transfer_id: Option<String>,
    /// How existing destination files are resolved, or `None` for the
    /// service's default.
    pub conflict_policy: Option<ConflictPolicy>,
    /// Whether files an earlier attempt finished are skipped.
    pub skip_existing: Option<bool>,
}

/// What an upload batch transferred, in terms the drawer can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SftpUploadBatchOutcome {
    /// Whether the user cancelled the batch before it finished.
    pub cancelled: bool,
    /// How many items the batch could not transfer.
    pub failed: usize,
    /// How many items the batch transferred.
    pub succeeded: usize,
}

/// One single-file upload, used when a failed upload is run again.
#[derive(Debug, Clone)]
pub struct SftpUploadFileRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the file reports its progress and completion under.
    pub transfer_id: String,
    /// The local file to send.
    pub local_path: String,
    /// The remote path the bytes are written to.
    pub remote_path: String,
}

/// One download pre-flight: which local files already exist.
#[derive(Debug, Clone)]
pub struct SftpCheckDownloadConflictsRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The remote files and folders the download would fetch.
    pub remote_paths: Vec<String>,
    /// The local directory they would land in.
    pub local_parent_path: String,
}

/// One download of remote paths into a local directory.
#[derive(Debug, Clone)]
pub struct SftpDownloadPathsRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the batch reports its progress and completion under.
    pub transfer_id: String,
    /// The remote files and folders to fetch.
    pub remote_paths: Vec<String>,
    /// The local directory they land in.
    pub local_parent_path: String,
    /// How existing local files are resolved, or `None` for the service's
    /// default.
    pub conflict_policy: Option<ConflictPolicy>,
    /// Whether files an earlier attempt finished are skipped.
    pub skip_existing: Option<bool>,
}

/// One single-file download.
#[derive(Debug, Clone)]
pub struct SftpDownloadFileRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the file reports its progress and completion under.
    pub transfer_id: String,
    /// The remote file to fetch.
    pub remote_path: String,
    /// The local path the bytes are written to.
    pub local_path: String,
}

/// One cancellation request for a running transfer.
#[derive(Debug, Clone)]
pub struct SftpCancelTransferRequest {
    /// The transfer or batch id the service registered.
    pub transfer_id: String,
}

/// Creates one directory, off the UI thread.
pub type SftpCreateDirectory = Arc<
    dyn Fn(SftpCreateDirectoryRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Renames one entry, off the UI thread.
pub type SftpRename = Arc<
    dyn Fn(SftpRenameRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Pre-scans one deletion, off the UI thread.
pub type SftpDeletePreview = Arc<
    dyn Fn(
            SftpDeletePreviewRequest,
        ) -> Pin<Box<dyn Future<Output = Result<DeletePreviewResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Runs one deletion batch, off the UI thread.
pub type SftpDeleteBatch = Arc<
    dyn Fn(
            SftpDeleteBatchRequest,
        ) -> Pin<Box<dyn Future<Output = Result<DeleteBatchStartResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Sets permission bits, off the UI thread.
pub type SftpSetPermissions = Arc<
    dyn Fn(SftpSetPermissionsRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Counts the destination files an upload would replace.
pub type SftpCheckUploadConflicts = Arc<
    dyn Fn(
            SftpCheckUploadConflictsRequest,
        ) -> Pin<Box<dyn Future<Output = Result<ConflictReport, String>> + Send>>
        + Send
        + Sync,
>;

/// Runs one upload batch, off the UI thread.
pub type SftpUploadPaths = Arc<
    dyn Fn(
            SftpUploadPathsRequest,
        ) -> Pin<Box<dyn Future<Output = Result<SftpUploadBatchOutcome, String>> + Send>>
        + Send
        + Sync,
>;

/// Counts the local files a download would replace.
pub type SftpCheckDownloadConflicts = Arc<
    dyn Fn(
            SftpCheckDownloadConflictsRequest,
        ) -> Pin<Box<dyn Future<Output = Result<ConflictReport, String>> + Send>>
        + Send
        + Sync,
>;

/// Runs one download batch, off the UI thread.
pub type SftpDownloadPaths = Arc<
    dyn Fn(SftpDownloadPathsRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Sends one local file, off the UI thread.
pub type SftpUploadFile = Arc<
    dyn Fn(SftpUploadFileRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Fetches one remote file, off the UI thread.
pub type SftpDownloadFile = Arc<
    dyn Fn(SftpDownloadFileRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Signals a running transfer to stop, off the UI thread.
pub type SftpCancelTransfer = Arc<
    dyn Fn(SftpCancelTransferRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// The operations one window's drawers run.
///
/// Cloning the set is cheap: each field is a shared closure, so a request can
/// take the set into its task and the UI thread keeps using it.
#[derive(Clone)]
pub struct SftpOperations {
    /// Creates a folder.
    pub create_directory: SftpCreateDirectory,
    /// Renames an entry.
    pub rename: SftpRename,
    /// Counts what a deletion would remove.
    pub preview_delete: SftpDeletePreview,
    /// Runs a deletion batch.
    pub delete_entries: SftpDeleteBatch,
    /// Sets permission bits.
    pub set_permissions: SftpSetPermissions,
    /// Counts what an upload would replace.
    pub check_upload_conflicts: SftpCheckUploadConflicts,
    /// Runs an upload batch.
    pub upload_paths: SftpUploadPaths,
    /// Counts what a download would replace.
    pub check_download_conflicts: SftpCheckDownloadConflicts,
    /// Runs a download batch.
    pub download_paths: SftpDownloadPaths,
    /// Fetches one remote file.
    pub download_file: SftpDownloadFile,
    /// Sends one local file, as a retried upload does.
    pub upload_file: SftpUploadFile,
    /// Stops a running transfer.
    pub cancel_transfer: SftpCancelTransfer,
    /// Searches, archives, opens files elsewhere and edits remote files.
    pub extra: SftpExtraOperations,
}

impl SftpOperations {
    /// Builds the operations that talk to a real server.
    pub fn live(services: Arc<AppServices>) -> Self {
        Self {
            create_directory: live::live_create_directory(Arc::clone(&services)),
            rename: live::live_rename(Arc::clone(&services)),
            preview_delete: live::live_preview_delete(Arc::clone(&services)),
            delete_entries: live::live_delete_entries(Arc::clone(&services)),
            set_permissions: live::live_set_permissions(Arc::clone(&services)),
            check_upload_conflicts: live::live_check_upload_conflicts(Arc::clone(&services)),
            upload_paths: live::live_upload_paths(Arc::clone(&services)),
            check_download_conflicts: live::live_check_download_conflicts(Arc::clone(&services)),
            download_paths: live::live_download_paths(Arc::clone(&services)),
            download_file: live::live_download_file(Arc::clone(&services)),
            upload_file: live::live_upload_file(Arc::clone(&services)),
            cancel_transfer: live::live_cancel_transfer(Arc::clone(&services)),
            extra: SftpExtraOperations::live(services),
        }
    }

    /// Builds an operation set whose every request fails.
    ///
    /// Tests and previews that never reach a server use it, so a stray action
    /// reports a plain message instead of opening a socket.
    pub fn unavailable() -> Self {
        Self {
            create_directory: Arc::new(|_| unavailable::<()>()),
            rename: Arc::new(|_| unavailable::<()>()),
            preview_delete: Arc::new(|_| unavailable::<DeletePreviewResult>()),
            delete_entries: Arc::new(|_| unavailable::<DeleteBatchStartResult>()),
            set_permissions: Arc::new(|_| unavailable::<()>()),
            check_upload_conflicts: Arc::new(|_| unavailable::<ConflictReport>()),
            upload_paths: Arc::new(|_| unavailable::<SftpUploadBatchOutcome>()),
            check_download_conflicts: Arc::new(|_| unavailable::<ConflictReport>()),
            download_paths: Arc::new(|_| unavailable::<()>()),
            download_file: Arc::new(|_| unavailable::<()>()),
            upload_file: Arc::new(|_| unavailable::<()>()),
            cancel_transfer: Arc::new(|_| unavailable::<()>()),
            extra: SftpExtraOperations::unavailable(),
        }
    }
}

/// The failure an injected operation set reports instead of reaching a server.
pub(super) fn unavailable<T: Send + 'static>()
-> Pin<Box<dyn Future<Output = Result<T, String>> + Send>> {
    Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
}

/// The entries a deletion request removes, built from the table's rows.
pub fn delete_entry_requests(entries: &[SftpDirectoryEntry]) -> Vec<DeleteEntryRequest> {
    entries
        .iter()
        .map(|entry| DeleteEntryRequest {
            path: entry.path.clone(),
            name: entry.name.clone(),
            is_dir: entry.is_dir,
        })
        .collect()
}
