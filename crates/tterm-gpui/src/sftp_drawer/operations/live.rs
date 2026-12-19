//! The live wiring of the drawer's entry operations.
//!
//! Each function turns one [`AppServices`] handle into the closure that
//! [`super::SftpOperations`] hands the controller. Every one of them delegates
//! to the same core service the Tauri command calls, so the two clients send
//! identical requests to a server.

use std::sync::Arc;

use tterm_core::connection_context;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::base::operations::{
    SftpCreateDirectoryDependencies, SftpCreateDirectoryInput, SftpRenameEntryDependencies,
    SftpRenameEntryInput, sftp_create_directory_service, sftp_rename_entry_service,
};
use tterm_core::sftp::internal::api::delete::operations::{
    SftpDeleteEntriesDependencies, SftpDeleteEntriesInput, SftpPreviewDeleteEntriesDependencies,
    SftpPreviewDeleteEntriesInput, sftp_delete_entries_service,
    sftp_preview_delete_entries_service,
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
    SftpCheckUploadConflictsInput, SftpUploadFileDependencies, SftpUploadFileInput,
    SftpUploadPathsDependencies, SftpUploadPathsInput, sftp_cancel_upload_service,
    sftp_check_upload_conflicts_service, sftp_upload_file_service, sftp_upload_paths_service,
};

use super::{
    SftpCancelTransfer, SftpCancelTransferRequest, SftpCheckDownloadConflicts,
    SftpCheckDownloadConflictsRequest, SftpCheckUploadConflicts, SftpCheckUploadConflictsRequest,
    SftpCreateDirectory, SftpCreateDirectoryRequest, SftpDeleteBatch, SftpDeleteBatchRequest,
    SftpDeletePreview, SftpDeletePreviewRequest, SftpDownloadFile, SftpDownloadFileRequest,
    SftpDownloadPaths, SftpDownloadPathsRequest, SftpRename, SftpRenameRequest, SftpSetPermissions,
    SftpSetPermissionsRequest, SftpUploadBatchOutcome, SftpUploadFile, SftpUploadFileRequest,
    SftpUploadPaths, SftpUploadPathsRequest,
};

pub(super) fn live_create_directory(services: Arc<AppServices>) -> SftpCreateDirectory {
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

pub(super) fn live_rename(services: Arc<AppServices>) -> SftpRename {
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

pub(super) fn live_preview_delete(services: Arc<AppServices>) -> SftpDeletePreview {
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

pub(super) fn live_delete_entries(services: Arc<AppServices>) -> SftpDeleteBatch {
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

pub(super) fn live_set_permissions(services: Arc<AppServices>) -> SftpSetPermissions {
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

pub(super) fn live_check_upload_conflicts(services: Arc<AppServices>) -> SftpCheckUploadConflicts {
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

pub(super) fn live_upload_paths(services: Arc<AppServices>) -> SftpUploadPaths {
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
                    transfer_id: request.transfer_id,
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

pub(super) fn live_check_download_conflicts(
    services: Arc<AppServices>,
) -> SftpCheckDownloadConflicts {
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

pub(super) fn live_download_paths(services: Arc<AppServices>) -> SftpDownloadPaths {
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

pub(super) fn live_download_file(services: Arc<AppServices>) -> SftpDownloadFile {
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

pub(super) fn live_upload_file(services: Arc<AppServices>) -> SftpUploadFile {
    Arc::new(move |request: SftpUploadFileRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_upload_file_service(
                SftpUploadFileDependencies {
                    context: connection_context::sftp(&services),
                    prompts: Arc::clone(&services.shared.prompts),
                    secrets: services.shared.secrets.clone(),
                    pool: Arc::clone(&services.sftp.pool),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: Arc::clone(&services.shared.events),
                },
                SftpUploadFileInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    local_path: request.local_path,
                    remote_path: request.remote_path,
                    transfer_id: request.transfer_id,
                },
            )
            .await
        })
    })
}

pub(super) fn live_cancel_transfer(services: Arc<AppServices>) -> SftpCancelTransfer {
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
