//! How the drawer's create, rename, delete and chmod requests reach the
//! server.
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
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::base::operations::{
    SftpCreateDirectoryDependencies, SftpCreateDirectoryInput, SftpRenameEntryDependencies,
    SftpRenameEntryInput, sftp_create_directory_service, sftp_rename_entry_service,
};
use tterm_core::sftp::internal::api::delete::operations::{
    SftpDeleteEntriesDependencies, SftpDeleteEntriesInput, SftpPreviewDeleteEntriesDependencies,
    SftpPreviewDeleteEntriesInput, sftp_delete_entries_service,
    sftp_preview_delete_entries_service,
};
use tterm_core::sftp::internal::api::delete::{
    DeleteBatchStartResult, DeleteEntryRequest, DeleteOptions, DeletePreviewResult,
};
use tterm_core::sftp::internal::api::permissions::operations::{
    SftpSetPermissionsDependencies, SftpSetPermissionsInput, sftp_set_permissions_service,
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
}

impl SftpOperations {
    /// Builds the operations that talk to a real server.
    pub fn live(services: Arc<AppServices>) -> Self {
        Self {
            create_directory: live_create_directory(Arc::clone(&services)),
            rename: live_rename(Arc::clone(&services)),
            preview_delete: live_preview_delete(Arc::clone(&services)),
            delete_entries: live_delete_entries(Arc::clone(&services)),
            set_permissions: live_set_permissions(services),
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
