//! How the drawer's search, archive, external-editor and remote-file-edit
//! requests reach the server.
//!
//! These operations go through [`SftpExtraOperations`] rather than
//! [`super::SftpOperations`] because they answer with their own results, and
//! some of them stream, so a drawer can replace them one at a time.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::external::ExternalEdit;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::archive::{
    CompressRequest, ExtractRequest, RemoteOperationResult,
};
use tterm_core::sftp::internal::api::edit::{
    SftpEditBaseline, SftpEditableFile, SftpSaveEditedFileResult,
};
use tterm_core::sftp::internal::api::external::{OpenIn, OpenWithChoices, UploadOutcome};
use tterm_core::sftp::internal::api::search::{SearchRequest, SearchSummary};
use tterm_core::sftp::search::SearchResultSink;
use tterm_platform::drag::{DragOutItem, DragOutResult};

use super::extra_live as live;
use super::unavailable;

/// One search of a folder tree for names matching a query.
pub struct SftpSearchEntriesRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the search is checked for cancellation under.
    pub search_id: String,
    /// What to look for, and where to look for it.
    pub request: SearchRequest,
    /// Where the matches go as they are found.
    pub on_event: Arc<dyn SearchResultSink>,
}

/// One compress request: entries of a folder packed into a new archive.
pub struct SftpCompressEntriesRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the operation is checked for cancellation under.
    pub operation_id: String,
    /// Which entries to pack, and into what.
    pub request: CompressRequest,
}

/// One extract request: an archive unpacked into a folder.
pub struct SftpExtractArchiveRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id the operation is checked for cancellation under.
    pub operation_id: String,
    /// Which archive to unpack, and where.
    pub request: ExtractRequest,
}

/// One cancellation request for a running search, compress or extract.
#[derive(Debug, Clone)]
pub struct SftpCancelRemoteOperationRequest {
    /// The search or operation id the service registered.
    pub operation_id: String,
}

/// One request to open a remote file in a program on this computer.
#[derive(Debug, Clone)]
pub struct SftpExternalEditOpenRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The remote file to open.
    pub path: String,
    /// Where the file should open.
    pub open_in: OpenIn,
    /// The id the download to the local copy reports under.
    pub transfer_id: Option<String>,
}

/// One request for the programs that could open a file of this kind.
#[derive(Debug, Clone)]
pub struct SftpExternalOpenWithChoicesRequest {
    /// The name of the file the user is choosing a program for.
    pub file_name: String,
}

/// One upload of a local copy over its remote file.
#[derive(Debug, Clone)]
pub struct SftpExternalEditUploadRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The id of the copy to upload.
    pub id: String,
    /// Whether a changed remote file is replaced anyway.
    pub overwrite: bool,
}

/// One request for the tab's files that are open in another program.
#[derive(Debug, Clone)]
pub struct SftpExternalEditListRequest {
    /// The tab whose open copies are listed.
    pub tab_id: String,
}

/// One request to stop watching a copy and remove it.
#[derive(Debug, Clone)]
pub struct SftpExternalEditStopRequest {
    /// The id of the copy to remove.
    pub id: String,
}

/// One request to show a copy in the file manager.
#[derive(Debug, Clone)]
pub struct SftpExternalEditRevealRequest {
    /// The id of the copy to show.
    pub id: String,
}

/// One request to load a remote file into the built-in editor.
#[derive(Debug, Clone)]
pub struct SftpOpenFileForEditRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The remote file to load.
    pub path: String,
}

/// One request to save the built-in editor's content over its remote file.
#[derive(Clone)]
pub struct SftpSaveEditedFileRequest {
    /// The tab whose pooled SFTP connection the request uses.
    pub tab_id: String,
    /// The connection options the tab was opened with; only the backend reads
    /// them.
    pub connection: PtyConnectionOptions,
    /// The remote file to write.
    pub path: String,
    /// The editor's content.
    pub content: String,
    /// The version the content was loaded from, which detects a remote change.
    pub baseline: SftpEditBaseline,
}

/// Searches a folder tree, off the UI thread.
pub type SftpSearchEntries = Arc<
    dyn Fn(
            SftpSearchEntriesRequest,
        ) -> Pin<Box<dyn Future<Output = Result<SearchSummary, String>> + Send>>
        + Send
        + Sync,
>;

/// Packs entries into a new archive, off the UI thread.
pub type SftpCompressEntries = Arc<
    dyn Fn(
            SftpCompressEntriesRequest,
        ) -> Pin<Box<dyn Future<Output = Result<RemoteOperationResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Unpacks an archive into a folder, off the UI thread.
pub type SftpExtractArchive = Arc<
    dyn Fn(
            SftpExtractArchiveRequest,
        ) -> Pin<Box<dyn Future<Output = Result<RemoteOperationResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Stops a running search, compress or extract, off the UI thread.
pub type SftpCancelRemoteOperation = Arc<
    dyn Fn(
            SftpCancelRemoteOperationRequest,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Opens a remote file in a program here, off the UI thread.
pub type SftpExternalEditOpen = Arc<
    dyn Fn(
            SftpExternalEditOpenRequest,
        ) -> Pin<Box<dyn Future<Output = Result<Option<ExternalEdit>, String>> + Send>>
        + Send
        + Sync,
>;

/// Lists the programs that could open a file, off the UI thread.
pub type SftpExternalOpenWithChoices = Arc<
    dyn Fn(
            SftpExternalOpenWithChoicesRequest,
        ) -> Pin<Box<dyn Future<Output = Result<OpenWithChoices, String>> + Send>>
        + Send
        + Sync,
>;

/// Uploads a local copy over its remote file, off the UI thread.
pub type SftpExternalEditUpload = Arc<
    dyn Fn(
            SftpExternalEditUploadRequest,
        ) -> Pin<Box<dyn Future<Output = Result<UploadOutcome, String>> + Send>>
        + Send
        + Sync,
>;

/// Lists the tab's open copies, off the UI thread.
pub type SftpExternalEditList = Arc<
    dyn Fn(SftpExternalEditListRequest) -> Pin<Box<dyn Future<Output = Vec<ExternalEdit>> + Send>>
        + Send
        + Sync,
>;

/// Stops watching a copy and removes it, off the UI thread.
pub type SftpExternalEditStop = Arc<
    dyn Fn(SftpExternalEditStopRequest) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Shows a copy in the file manager, off the UI thread.
pub type SftpExternalEditReveal = Arc<
    dyn Fn(
            SftpExternalEditRevealRequest,
        ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// Loads a remote file into the built-in editor, off the UI thread.
pub type SftpOpenFileForEdit = Arc<
    dyn Fn(
            SftpOpenFileForEditRequest,
        ) -> Pin<Box<dyn Future<Output = Result<SftpEditableFile, String>> + Send>>
        + Send
        + Sync,
>;

/// Saves the built-in editor's content over its remote file, off the UI
/// thread.
pub type SftpSaveEditedFile = Arc<
    dyn Fn(
            SftpSaveEditedFileRequest,
        )
            -> Pin<Box<dyn Future<Output = Result<SftpSaveEditedFileResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Starts a native drag-out session while the initiating mouse button is held.
pub type SftpStartDragOut = Arc<
    dyn Fn(Vec<DragOutItem>) -> Pin<Box<dyn Future<Output = Result<DragOutResult, String>> + Send>>
        + Send
        + Sync,
>;

/// Notifies the local file manager to refresh a drop target directory.
pub type SftpRefreshDropFolder =
    Arc<dyn Fn(PathBuf) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync>;

/// The search, archive, external-editor and remote-file-edit operations one
/// window's drawers run.
///
/// Cloning the set is cheap: each field is a shared closure, so a request can
/// take the set into its task and the UI thread keeps using it.
#[derive(Clone)]
pub struct SftpExtraOperations {
    /// Searches a folder tree for names matching a query.
    pub search_entries: SftpSearchEntries,
    /// Packs entries into a new archive.
    pub compress_entries: SftpCompressEntries,
    /// Unpacks an archive into a folder.
    pub extract_archive: SftpExtractArchive,
    /// Stops a running search, compress or extract.
    pub cancel_remote_operation: SftpCancelRemoteOperation,
    /// Opens a remote file in a program here.
    pub external_edit_open: SftpExternalEditOpen,
    /// Lists the programs that could open a file.
    pub external_open_with_choices: SftpExternalOpenWithChoices,
    /// Uploads a local copy over its remote file.
    pub external_edit_upload: SftpExternalEditUpload,
    /// Lists the tab's open copies.
    pub external_edit_list: SftpExternalEditList,
    /// Stops watching a copy and removes it.
    pub external_edit_stop: SftpExternalEditStop,
    /// Shows a copy in the file manager.
    pub external_edit_reveal: SftpExternalEditReveal,
    /// Loads a remote file into the built-in editor.
    pub open_file_for_edit: SftpOpenFileForEdit,
    /// Saves the built-in editor's content over its remote file.
    pub save_edited_file: SftpSaveEditedFile,
    /// Whether the platform can report the folder a drag-out was dropped on.
    pub supports_drag_out: bool,
    /// Starts a native drag of remote rows.
    pub start_drag_out: SftpStartDragOut,
    /// Lists a drop target again once a drag-out's download ends.
    pub refresh_drop_folder: SftpRefreshDropFolder,
}

impl SftpExtraOperations {
    /// Whether the platform can report the folder a drag-out was dropped on.
    pub fn supports_drag_out(&self) -> bool {
        self.supports_drag_out
    }
    /// Builds the operations that talk to a real server.
    pub fn live(services: Arc<AppServices>) -> Self {
        Self {
            search_entries: live::live_search_entries(Arc::clone(&services)),
            compress_entries: live::live_compress_entries(Arc::clone(&services)),
            extract_archive: live::live_extract_archive(Arc::clone(&services)),
            cancel_remote_operation: live::live_cancel_remote_operation(Arc::clone(&services)),
            external_edit_open: live::live_external_edit_open(Arc::clone(&services)),
            external_open_with_choices: live::live_external_open_with_choices(Arc::clone(
                &services,
            )),
            external_edit_upload: live::live_external_edit_upload(Arc::clone(&services)),
            external_edit_list: live::live_external_edit_list(Arc::clone(&services)),
            external_edit_stop: live::live_external_edit_stop(Arc::clone(&services)),
            external_edit_reveal: live::live_external_edit_reveal(Arc::clone(&services)),
            open_file_for_edit: live::live_open_file_for_edit(Arc::clone(&services)),
            save_edited_file: live::live_save_edited_file(Arc::clone(&services)),
            supports_drag_out: cfg!(any(target_os = "macos", target_os = "windows")),
            start_drag_out: live::live_start_drag_out(Arc::clone(&services)),
            refresh_drop_folder: live::live_refresh_drop_folder(Arc::clone(&services)),
        }
    }

    /// Builds an operation set whose every request fails.
    ///
    /// Tests and previews that never reach a server use it, so a stray action
    /// reports a plain message instead of opening a socket. Listing the open
    /// copies answers with none for the same reason.
    pub fn unavailable() -> Self {
        Self {
            search_entries: Arc::new(|_| unavailable::<SearchSummary>()),
            compress_entries: Arc::new(|_| unavailable::<RemoteOperationResult>()),
            extract_archive: Arc::new(|_| unavailable::<RemoteOperationResult>()),
            cancel_remote_operation: Arc::new(|_| unavailable::<()>()),
            external_edit_open: Arc::new(|_| unavailable::<Option<ExternalEdit>>()),
            external_open_with_choices: Arc::new(|_| unavailable::<OpenWithChoices>()),
            external_edit_upload: Arc::new(|_| unavailable::<UploadOutcome>()),
            external_edit_list: Arc::new(|_| unavailable_list()),
            external_edit_stop: Arc::new(|_| unavailable::<()>()),
            external_edit_reveal: Arc::new(|_| unavailable::<()>()),
            open_file_for_edit: Arc::new(|_| unavailable::<SftpEditableFile>()),
            save_edited_file: Arc::new(|_| unavailable::<SftpSaveEditedFileResult>()),
            supports_drag_out: false,
            start_drag_out: Arc::new(|_| unavailable::<DragOutResult>()),
            refresh_drop_folder: Arc::new(|_| unavailable::<()>()),
        }
    }
}

/// The empty answer an injected operation set reports for a tab's open copies.
fn unavailable_list() -> Pin<Box<dyn Future<Output = Vec<ExternalEdit>> + Send>> {
    Box::pin(async { Vec::new() })
}
