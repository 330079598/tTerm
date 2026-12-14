//! The live wiring of the drawer's search, archive, external-editor and
//! remote-file-edit operations.
//!
//! Each function turns one [`AppServices`] handle into the closure that
//! [`super::extra::SftpExtraOperations`] hands the controller. Every one of
//! them delegates to the same core service the Tauri command calls, so the two
//! clients send identical requests to a server.

use std::path::PathBuf;
use std::sync::Arc;

use tterm_core::connection_context;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::archive::operations::{
    SftpCancelRemoteOperationDependencies, SftpCancelRemoteOperationInput,
    SftpCompressEntriesDependencies, SftpCompressEntriesInput, SftpExtractArchiveDependencies,
    SftpExtractArchiveInput, sftp_cancel_remote_operation_service, sftp_compress_entries_service,
    sftp_extract_archive_service,
};
use tterm_core::sftp::internal::api::edit::operations::{
    SftpOpenFileForEditDependencies, SftpOpenFileForEditInput, SftpSaveEditedFileDependencies,
    SftpSaveEditedFileInput, sftp_open_file_for_edit_service, sftp_save_edited_file_service,
};
use tterm_core::sftp::internal::api::external::operations::{
    SftpExternalEditListDependencies, SftpExternalEditListInput, SftpExternalEditOpenDependencies,
    SftpExternalEditOpenInput, SftpExternalEditRevealInput, SftpExternalEditStopDependencies,
    SftpExternalEditStopInput, SftpExternalEditUploadDependencies, SftpExternalEditUploadInput,
    SftpExternalOpenWithChoicesInput, sftp_external_edit_list_service,
    sftp_external_edit_open_service, sftp_external_edit_reveal_service,
    sftp_external_edit_stop_service, sftp_external_edit_upload_service,
    sftp_external_open_with_choices_service,
};
use tterm_core::sftp::internal::api::search::operations::{
    SftpSearchEntriesDependencies, SftpSearchEntriesInput, sftp_search_entries_service,
};
use tterm_platform::drag::DragOutItem;

use super::extra::{
    SftpCancelRemoteOperation, SftpCancelRemoteOperationRequest, SftpCompressEntries,
    SftpCompressEntriesRequest, SftpExternalEditList, SftpExternalEditListRequest,
    SftpExternalEditOpen, SftpExternalEditOpenRequest, SftpExternalEditReveal,
    SftpExternalEditRevealRequest, SftpExternalEditStop, SftpExternalEditStopRequest,
    SftpExternalEditUpload, SftpExternalEditUploadRequest, SftpExternalOpenWithChoices,
    SftpExternalOpenWithChoicesRequest, SftpExtractArchive, SftpExtractArchiveRequest,
    SftpOpenFileForEdit, SftpOpenFileForEditRequest, SftpRefreshDropFolder, SftpSaveEditedFile,
    SftpSaveEditedFileRequest, SftpSearchEntries, SftpSearchEntriesRequest, SftpStartDragOut,
};

pub(super) fn live_search_entries(services: Arc<AppServices>) -> SftpSearchEntries {
    Arc::new(move |request: SftpSearchEntriesRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_search_entries_service(
                SftpSearchEntriesDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                    cancel: services.sftp.transfer_cancel.clone(),
                },
                SftpSearchEntriesInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    search_id: request.search_id,
                    request: request.request,
                    on_event: request.on_event,
                },
            )
            .await
        })
    })
}

pub(super) fn live_compress_entries(services: Arc<AppServices>) -> SftpCompressEntries {
    Arc::new(move |request: SftpCompressEntriesRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_compress_entries_service(
                SftpCompressEntriesDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                    cancel: services.sftp.transfer_cancel.clone(),
                },
                SftpCompressEntriesInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    operation_id: request.operation_id,
                    request: request.request,
                },
            )
            .await
        })
    })
}

pub(super) fn live_extract_archive(services: Arc<AppServices>) -> SftpExtractArchive {
    Arc::new(move |request: SftpExtractArchiveRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_extract_archive_service(
                SftpExtractArchiveDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                    cancel: services.sftp.transfer_cancel.clone(),
                },
                SftpExtractArchiveInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    operation_id: request.operation_id,
                    request: request.request,
                },
            )
            .await
        })
    })
}

pub(super) fn live_cancel_remote_operation(
    services: Arc<AppServices>,
) -> SftpCancelRemoteOperation {
    Arc::new(move |request: SftpCancelRemoteOperationRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_cancel_remote_operation_service(
                SftpCancelRemoteOperationDependencies {
                    cancel: services.sftp.transfer_cancel.clone(),
                },
                SftpCancelRemoteOperationInput {
                    operation_id: request.operation_id,
                },
            )
            .await
        })
    })
}

pub(super) fn live_external_edit_open(services: Arc<AppServices>) -> SftpExternalEditOpen {
    Arc::new(move |request: SftpExternalEditOpenRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_edit_open_service(
                SftpExternalEditOpenDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: services.shared.events.clone(),
                    state: services.sftp.external_edit.clone(),
                    opener: services.shared.platform.open.clone(),
                    paths: services.shared.paths.clone(),
                },
                SftpExternalEditOpenInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    path: request.path,
                    open_in: request.open_in,
                    transfer_id: request.transfer_id,
                },
            )
            .await
        })
    })
}

pub(super) fn live_external_open_with_choices(
    services: Arc<AppServices>,
) -> SftpExternalOpenWithChoices {
    Arc::new(move |request: SftpExternalOpenWithChoicesRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_open_with_choices_service(
                services.shared.platform.open.clone(),
                SftpExternalOpenWithChoicesInput {
                    file_name: request.file_name,
                },
            )
            .await
        })
    })
}

pub(super) fn live_external_edit_upload(services: Arc<AppServices>) -> SftpExternalEditUpload {
    Arc::new(move |request: SftpExternalEditUploadRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_edit_upload_service(
                SftpExternalEditUploadDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                    cancel: services.sftp.transfer_cancel.clone(),
                    events: services.shared.events.clone(),
                    state: services.sftp.external_edit.clone(),
                },
                SftpExternalEditUploadInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    id: request.id,
                    overwrite: request.overwrite,
                },
            )
            .await
        })
    })
}

pub(super) fn live_external_edit_list(services: Arc<AppServices>) -> SftpExternalEditList {
    Arc::new(move |request: SftpExternalEditListRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_edit_list_service(
                SftpExternalEditListDependencies {
                    state: services.sftp.external_edit.clone(),
                },
                SftpExternalEditListInput {
                    tab_id: request.tab_id,
                },
            )
            .await
        })
    })
}

pub(super) fn live_external_edit_stop(services: Arc<AppServices>) -> SftpExternalEditStop {
    Arc::new(move |request: SftpExternalEditStopRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_edit_stop_service(
                SftpExternalEditStopDependencies {
                    state: services.sftp.external_edit.clone(),
                },
                SftpExternalEditStopInput { id: request.id },
            )
            .await
        })
    })
}

pub(super) fn live_external_edit_reveal(services: Arc<AppServices>) -> SftpExternalEditReveal {
    Arc::new(move |request: SftpExternalEditRevealRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_external_edit_reveal_service(
                services.sftp.external_edit.clone(),
                services.shared.platform.open.clone(),
                SftpExternalEditRevealInput { id: request.id },
            )
            .await
        })
    })
}

pub(super) fn live_open_file_for_edit(services: Arc<AppServices>) -> SftpOpenFileForEdit {
    Arc::new(move |request: SftpOpenFileForEditRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_open_file_for_edit_service(
                SftpOpenFileForEditDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                },
                SftpOpenFileForEditInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    path: request.path,
                },
            )
            .await
        })
    })
}

pub(super) fn live_save_edited_file(services: Arc<AppServices>) -> SftpSaveEditedFile {
    Arc::new(move |request: SftpSaveEditedFileRequest| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            sftp_save_edited_file_service(
                SftpSaveEditedFileDependencies {
                    context: connection_context::sftp(&services),
                    prompts: services.shared.prompts.clone(),
                    secrets: services.shared.secrets.clone(),
                    pool: services.sftp.pool.clone(),
                },
                SftpSaveEditedFileInput {
                    tab_id: request.tab_id,
                    connection: Some(request.connection),
                    path: request.path,
                    content: request.content,
                    baseline: request.baseline,
                },
            )
            .await
        })
    })
}

pub(super) fn live_start_drag_out(services: Arc<AppServices>) -> SftpStartDragOut {
    Arc::new(move |items: Vec<DragOutItem>| {
        let services = Arc::clone(&services);
        Box::pin(async move { services.shared.platform.file_drag.start(items).await })
    })
}

pub(super) fn live_refresh_drop_folder(services: Arc<AppServices>) -> SftpRefreshDropFolder {
    Arc::new(move |directory: PathBuf| {
        let services = Arc::clone(&services);
        Box::pin(async move {
            services
                .shared
                .platform
                .file_drag
                .refresh_folder(directory)
                .await
        })
    })
}
