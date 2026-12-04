//! How the drawer's create, rename, delete, chmod and transfer requests
//! reach the server.
//!
//! The drawer's controller never calls a service directly. It sends one
//! request through [`SftpOperations`], whose live set delegates to the same
//! services the Tauri commands call, and whose tests replace with an
//! in-memory answer, the way [`super::loader`] does for listings.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::connection_context;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::services::AppServices;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::base::operations::{
    SftpCreateDirectoryDependencies, SftpCreateDirectoryInput, SftpRenameEntryDependencies,
    SftpRenameEntryInput, sftp_create_directory_service, sftp_rename_entry_service,
};
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::api::delete::operations::{
    SftpDeleteEntriesDependencies, SftpDeleteEntriesInput, SftpPreviewDeleteEntriesDependencies,
    SftpPreviewDeleteEntriesInput, sftp_delete_entries_service,
    sftp_preview_delete_entries_service,
};
use tterm_core::sftp::internal::api::delete::{
    DeleteBatchStartResult, DeleteEntryRequest, DeleteOptions, DeletePreviewResult,
};
use tterm_core::sftp::internal::api::download::operations::{
    SftpCheckDownloadConflictsDependencies, SftpCheckDownloadConflictsInput,
    SftpDownloadFileDependencies, SftpDownloadFileInput, SftpDownloadPathsDependencies,
    SftpDownloadPathsInput, sftp_check_download_conflicts_service, sftp_download_file_service,
    sftp_download_paths_service,
};
use tterm_core::sftp::internal::api::permissions::operations::{
    SftpSetPermissionsDependencies, SftpSetPermissionsInput, sftp_set_permissions_service,
};
use tterm_core::sftp::internal::api::upload::operations::{
    SftpCancelUploadDependencies, SftpCancelUploadInput, SftpCheckUploadConflictsDependencies,
    SftpCheckUploadConflictsInput, SftpUploadPathsDependencies, SftpUploadPathsInput,
    sftp_cancel_upload_service, sftp_check_upload_conflicts_service, sftp_upload_paths_service,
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
    /// Stops a running transfer.
    pub cancel_transfer: SftpCancelTransfer,
}

impl SftpOperations {
    /// Builds the operations that talk to a real server.
    pub fn live(services: Arc<AppServices>) -> Self {
        Self {
            create_directory: live_create_directory(Arc::clone(&services)),
            rename: live_rename(Arc::clone(&services)),
            preview_delete: live_preview_delete(Arc::clone(&services)),
            delete_entries: live_delete_entries(Arc::clone(&services)),
            set_permissions: live_set_permissions(Arc::clone(&services)),
            check_upload_conflicts: live_check_upload_conflicts(Arc::clone(&services)),
            upload_paths: live_upload_paths(Arc::clone(&services)),
            check_download_conflicts: live_check_download_conflicts(Arc::clone(&services)),
            download_paths: live_download_paths(Arc::clone(&services)),
            download_file: live_download_file(Arc::clone(&services)),
            cancel_transfer: live_cancel_transfer(services),
        }
    }

    /// Builds an operation set whose every request fails.
    ///
    /// Tests and previews that never reach a server use it, so a stray action
    /// reports a plain message instead of opening a socket.
    pub fn unavailable() -> Self {
        Self {
            create_directory: Arc::new(|_| unavailable_unit()),
            rename: Arc::new(|_| unavailable_unit()),
            preview_delete: Arc::new(|_| unavailable_preview()),
            delete_entries: Arc::new(|_| unavailable_batch()),
            set_permissions: Arc::new(|_| unavailable_unit()),
            check_upload_conflicts: Arc::new(|_| unavailable_report()),
            upload_paths: Arc::new(|_| unavailable_upload()),
            check_download_conflicts: Arc::new(|_| unavailable_report()),
            download_paths: Arc::new(|_| unavailable_unit()),
            download_file: Arc::new(|_| unavailable_unit()),
            cancel_transfer: Arc::new(|_| unavailable_unit()),
        }
    }
}

fn live_create_directory(services: Arc<AppServices>) -> SftpCreateDirectory {
    Arc::new(move |request: SftpCreateDirectoryRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_create_directory_service(
                SftpCreateDirectoryDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpCreateDirectoryInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    path: request.path,
                },
            )
            .await
        })
    })
}

fn live_rename(services: Arc<AppServices>) -> SftpRename {
    Arc::new(move |request: SftpRenameRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_rename_entry_service(
                SftpRenameEntryDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpRenameEntryInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    old_path: request.old_path,
                    new_path: request.new_path,
                },
            )
            .await
        })
    })
}

fn live_preview_delete(services: Arc<AppServices>) -> SftpDeletePreview {
    Arc::new(move |request: SftpDeletePreviewRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_preview_delete_entries_service(
                SftpPreviewDeleteEntriesDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpPreviewDeleteEntriesInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    entries: request.entries,
                },
            )
            .await
        })
    })
}

fn live_delete_entries(services: Arc<AppServices>) -> SftpDeleteBatch {
    Arc::new(move |request: SftpDeleteBatchRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_delete_entries_service(
                SftpDeleteEntriesDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                    events: Arc::clone(&services.shared.events),
                },
                SftpDeleteEntriesInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    entries: request.entries,
                    options: request.options,
                },
            )
            .await
        })
    })
}

fn live_set_permissions(services: Arc<AppServices>) -> SftpSetPermissions {
    Arc::new(move |request: SftpSetPermissionsRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_set_permissions_service(
                SftpSetPermissionsDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpSetPermissionsInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    paths: request.paths,
                    mode: request.mode,
                },
            )
            .await
        })
    })
}

fn live_check_upload_conflicts(services: Arc<AppServices>) -> SftpCheckUploadConflicts {
    Arc::new(move |request: SftpCheckUploadConflictsRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_check_upload_conflicts_service(
                SftpCheckUploadConflictsDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpCheckUploadConflictsInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    local_paths: request.local_paths,
                    remote_base_path: request.remote_base_path,
                },
            )
            .await
        })
    })
}

fn live_upload_paths(services: Arc<AppServices>) -> SftpUploadPaths {
    Arc::new(move |request: SftpUploadPathsRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_upload_paths_service(
                SftpUploadPathsDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: Arc::clone(&services.shared.events),
                },
                SftpUploadPathsInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    local_paths: request.local_paths,
                    remote_base_path: request.remote_base_path,
                    skip_existing: request.skip_existing,
                    conflict_policy: request.conflict_policy,
                },
            )
            .await
            .map(|result| SftpUploadBatchOutcome {
                cancelled: result.cancelled(),
                failed: result.failed(),
                succeeded: result.succeeded(),
            })
        })
    })
}

fn live_check_download_conflicts(services: Arc<AppServices>) -> SftpCheckDownloadConflicts {
    Arc::new(move |request: SftpCheckDownloadConflictsRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_check_download_conflicts_service(
                SftpCheckDownloadConflictsDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                },
                SftpCheckDownloadConflictsInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    remote_paths: request.remote_paths,
                    local_parent_path: request.local_parent_path,
                },
            )
            .await
        })
    })
}

fn live_download_paths(services: Arc<AppServices>) -> SftpDownloadPaths {
    Arc::new(move |request: SftpDownloadPathsRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_download_paths_service(
                SftpDownloadPathsDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: Arc::clone(&services.shared.events),
                },
                SftpDownloadPathsInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    transfer_id: request.transfer_id,
                    remote_paths: request.remote_paths,
                    local_parent_path: request.local_parent_path,
                    skip_existing: request.skip_existing,
                    conflict_policy: request.conflict_policy,
                },
            )
            .await
        })
    })
}

fn live_download_file(services: Arc<AppServices>) -> SftpDownloadFile {
    Arc::new(move |request: SftpDownloadFileRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_download_file_service(
                SftpDownloadFileDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: Arc::clone(&services.shared.events),
                },
                SftpDownloadFileInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    transfer_id: request.transfer_id,
                    remote_path: request.remote_path,
                    local_path: request.local_path,
                },
            )
            .await
        })
    })
}

fn live_cancel_transfer(services: Arc<AppServices>) -> SftpCancelTransfer {
    Arc::new(move |request: SftpCancelTransferRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_cancel_upload_service(
                SftpCancelUploadDependencies {
                    cancel: services.sftp.transfer_cancel.clone(),
                },
                SftpCancelUploadInput {
                    transfer_id: request.transfer_id,
                },
            )
            .await
        })
    })
}

fn unavailable_unit() -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
    Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
}

fn unavailable_preview() -> Pin<Box<dyn Future<Output = Result<DeletePreviewResult, String>> + Send>>
{
    Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
}

fn unavailable_batch()
-> Pin<Box<dyn Future<Output = Result<DeleteBatchStartResult, String>> + Send>> {
    Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
}

fn unavailable_report() -> Pin<Box<dyn Future<Output = Result<ConflictReport, String>> + Send>> {
    Box::pin(async { Err(SFTP_OPERATIONS_UNAVAILABLE.to_owned()) })
}

fn unavailable_upload()
-> Pin<Box<dyn Future<Output = Result<SftpUploadBatchOutcome, String>> + Send>> {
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
