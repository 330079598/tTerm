//! Uploads, downloads and the events that report them.
//!
//! The flow follows `useSftpUploads.ts` and `useSftpDownloads.ts`: a transfer
//! runs a conflict pre-flight first, a collision holds it behind the conflict
//! prompt, and the service's own events keep the drawer's transfer list in
//! step. Deletions are routed here too, so one call decides what a finished
//! event asks the view to do.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::internal::api::conflict::ConflictReport;

use super::super::dialog_state::SftpConflictDirection;
use super::super::loader::SftpDirectoryLoader;
use super::super::operations::extra::SftpRefreshDropFolder;
use super::super::operations::{
    SftpCancelTransferRequest, SftpCheckUploadConflictsRequest, SftpDownloadFileRequest,
    SftpDownloadPaths, SftpDownloadPathsRequest, SftpUploadBatchOutcome, SftpUploadPaths,
    SftpUploadPathsRequest,
};
use super::super::state::{SftpDrawerState, SftpStatusNotice};
use super::super::transfers::{
    PendingTransfer, SftpTransferDirection, SftpTransferItem, SftpTransferStatus,
};
use super::actions::refresh_listing;
use super::drag_out::{DownloadPathsCheck, run_download_paths_check};
use super::transfer_retry::{TransferLifecycleEvent, emit};
use super::{SftpDrawerController, SftpWake, Shared, begin_refresh};
use crate::transfer_manager::store::DownloadBatchRegistration;

/// What one SFTP event asks the view to do afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SftpEventEffect {
    /// Whether the drawer applied the event.
    pub handled: bool,
    /// Whether the view should list the tab's directory again.
    pub needs_refresh: bool,
}

impl SftpEventEffect {
    /// The effect of an event no drawer follows.
    const IGNORED: Self = Self {
        handled: false,
        needs_refresh: false,
    };
}

impl SftpDrawerController {
    /// Uploads `local_paths` into the directory the tab's drawer shows.
    ///
    /// An empty list is refused before anything is sent. The destination is
    /// checked for conflicts first: a collision stores the transfer and opens
    /// the prompt, while a clean destination starts the batch at once.
    /// Returns whether a request was started.
    pub fn start_upload(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        local_paths: Vec<String>,
    ) -> bool {
        let paths: Vec<String> = local_paths
            .into_iter()
            .filter(|path| !path.is_empty())
            .collect();
        if paths.is_empty() {
            return false;
        }
        let Some(remote_base_path) = self.with_state(tab_id, |state| state.current_path.clone())
        else {
            return false;
        };
        if self
            .with_state_mut(tab_id, |state| {
                state.checking_conflicts = true;
                state.error = None;
            })
            .is_none()
        {
            return false;
        }
        let connection = self.connection_for(tab_id, &connection);
        let check = self.operations_snapshot().check_upload_conflicts;
        let upload = self.operations_snapshot().upload_paths;
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let request = SftpCheckUploadConflictsRequest {
            tab_id: tab.clone(),
            connection: connection.clone(),
            local_paths: paths.clone(),
            remote_base_path: remote_base_path.clone(),
        };
        self.runtime.spawn(async move {
            match (check)(request).await {
                Ok(report) if report.total > 0 => {
                    hold_upload(&shared, &tab, paths, remote_base_path, report);
                    (wake)();
                }
                Ok(_) => {
                    stop_conflict_check(&shared, &tab);
                    let request = SftpUploadPathsRequest {
                        tab_id: tab.clone(),
                        connection: connection.clone(),
                        local_paths: paths,
                        remote_base_path,
                        transfer_id: None,
                        conflict_policy: None,
                        skip_existing: None,
                    };
                    run_upload(&shared, &wake, &loader, &upload, &tab, connection, request).await;
                }
                Err(error) => {
                    fail_conflict_check(&shared, &tab, error);
                    (wake)();
                }
            }
        });
        true
    }

    /// Downloads one remote file to `local_path`.
    ///
    /// The row is registered before the request leaves, so the list shows the
    /// transfer from its first byte. Returns whether the request was started.
    pub fn start_download_file(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        remote_path: String,
        local_path: String,
    ) -> bool {
        if remote_path.is_empty() || local_path.is_empty() {
            return false;
        }
        let connection = self.connection_for(tab_id, &connection);
        let transfer_id = uuid::Uuid::new_v4().to_string();
        let file_name = file_name_from_remote(&remote_path);
        let registered = self
            .with_state_mut(tab_id, |state| {
                state.error = None;
                state.register_transfer(SftpTransferItem {
                    id: transfer_id.clone(),
                    direction: SftpTransferDirection::Download,
                    file_name: file_name.clone(),
                    remote_path: remote_path.clone(),
                    transferred: 0,
                    total: 0,
                    status: SftpTransferStatus::Pending,
                    error: None,
                });
            })
            .is_some();
        if !registered {
            return false;
        }
        emit(
            &self.shared,
            TransferLifecycleEvent::DownloadFileStarted {
                id: transfer_id.clone(),
                tab_id: tab_id.to_owned(),
                file_name,
                remote_path: remote_path.clone(),
                local_path: local_path.clone(),
            },
        );
        let download = self.operations_snapshot().download_file;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let request = SftpDownloadFileRequest {
            tab_id: tab.clone(),
            connection,
            transfer_id: transfer_id.clone(),
            remote_path,
            local_path,
        };
        self.runtime.spawn(async move {
            let outcome = (download)(request).await;
            finish_download(&shared, &tab, &transfer_id, outcome.clone());
            emit(
                &shared,
                TransferLifecycleEvent::DownloadFinished {
                    id: transfer_id,
                    outcome,
                },
            );
            (wake)();
        });
        true
    }

    /// Downloads `remote_paths` into `local_parent_path`.
    ///
    /// The destination is checked for conflicts first: a collision stores the
    /// transfer and opens the prompt, while a clean destination starts the
    /// batch at once. Returns whether a request was started.
    pub fn start_download_paths(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        remote_paths: Vec<String>,
        local_parent_path: String,
    ) -> bool {
        self.start_download_paths_with_refresh(
            tab_id,
            connection,
            remote_paths,
            local_parent_path,
            false,
        )
    }

    /// Downloads `remote_paths` into `local_parent_path`, refreshing the drop
    /// target once the batch ends when `refresh_drop_folder` is set.
    ///
    /// Returns whether a request was started.
    pub(super) fn start_download_paths_with_refresh(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        remote_paths: Vec<String>,
        local_parent_path: String,
        refresh_drop_folder: bool,
    ) -> bool {
        if remote_paths.is_empty() || local_parent_path.is_empty() {
            if refresh_drop_folder && !local_parent_path.is_empty() {
                self.spawn_refresh_drop_folder(PathBuf::from(local_parent_path));
            }
            return false;
        }
        if self
            .with_state_mut(tab_id, |state| {
                state.checking_conflicts = true;
                state.error = None;
            })
            .is_none()
        {
            if refresh_drop_folder {
                self.spawn_refresh_drop_folder(PathBuf::from(local_parent_path));
            }
            return false;
        }
        let operations = self.operations_snapshot();
        self.runtime
            .spawn(run_download_paths_check(DownloadPathsCheck {
                runtime: self.runtime.clone(),
                shared: Arc::clone(&self.shared),
                wake: Arc::clone(&self.wake),
                check: operations.check_download_conflicts,
                download: operations.download_paths,
                refresh: operations.extra.refresh_drop_folder,
                tab_id: tab_id.to_owned(),
                connection: self.connection_for(tab_id, &connection),
                remote_paths,
                local_parent_path,
                refresh_drop_folder,
            }));
        true
    }

    /// Resolves the conflict prompt and starts the transfer it held back.
    ///
    /// `None` cancels the transfer, which drops it and the prompt. Returns
    /// whether a transfer was started.
    pub fn confirm_conflict_and_transfer(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        chosen: Option<ConflictPolicy>,
    ) -> bool {
        let policy = self.resolve_conflict(tab_id, chosen);
        let pending = self
            .with_state_mut(tab_id, |state| state.pending_transfer.take())
            .flatten();
        let Some(policy) = policy else {
            if let Some(PendingTransfer::Download {
                local_parent_path,
                refresh_drop_folder: true,
                ..
            }) = pending
            {
                self.spawn_refresh_drop_folder(PathBuf::from(local_parent_path));
            }
            return false;
        };
        let Some(pending) = pending else {
            return false;
        };
        let connection = self.connection_for(tab_id, &connection);
        match pending {
            PendingTransfer::Upload {
                local_paths,
                remote_base_path,
            } => {
                let upload = self.operations_snapshot().upload_paths;
                let loader = self.loader_snapshot();
                let shared = Arc::clone(&self.shared);
                let wake = Arc::clone(&self.wake);
                let tab = tab_id.to_owned();
                let request = SftpUploadPathsRequest {
                    tab_id: tab.clone(),
                    connection: connection.clone(),
                    local_paths,
                    remote_base_path,
                    transfer_id: None,
                    conflict_policy: Some(policy),
                    skip_existing: None,
                };
                self.runtime.spawn(async move {
                    run_upload(&shared, &wake, &loader, &upload, &tab, connection, request).await;
                });
                true
            }
            PendingTransfer::Download {
                remote_paths,
                local_parent_path,
                refresh_drop_folder,
            } => start_download_batch(DownloadBatch {
                runtime: self.runtime.clone(),
                shared: Arc::clone(&self.shared),
                wake: Arc::clone(&self.wake),
                download: self.operations_snapshot().download_paths,
                tab_id: tab_id.to_owned(),
                connection,
                remote_paths,
                local_parent_path,
                policy: Some(policy),
                refresh_drop_folder: refresh_drop_folder
                    .then(|| self.operations_snapshot().extra.refresh_drop_folder),
            }),
        }
    }

    /// Asks the service to stop one running transfer.
    ///
    /// The transfer's row turns canceled when its own completion event
    /// arrives, so a cancellation the service refuses still reports the
    /// transfer's real outcome. Returns whether the request was started.
    pub fn cancel_transfer(&self, tab_id: &str, transfer_id: &str) -> bool {
        let known = self
            .with_state(tab_id, |state| state.transfer(transfer_id).is_some())
            .unwrap_or(false);
        if !known {
            return false;
        }
        let cancel = self.operations_snapshot().cancel_transfer;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let id = transfer_id.to_owned();
        let request = SftpCancelTransferRequest { transfer_id: id };
        self.runtime.spawn(async move {
            if let Err(error) = (cancel)(request).await {
                fail_transfer(&shared, &tab, error);
            }
            (wake)();
        });
        true
    }

    /// Drops the tab's finished transfers, keeping the running ones.
    pub fn clear_finished_transfers(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.clear_finished_transfers();
        }
    }

    /// Routes one SFTP event to the drawer of the tab it names.
    ///
    /// Deletions and transfers are both applied here. A completed deletion
    /// always asks for a refresh, whether it succeeded or left rows behind,
    /// and so does a finished upload batch.
    pub fn handle_sftp_event(&self, event: &SftpEvent) -> SftpEventEffect {
        if let SftpEvent::ExternalEditChanged(edit) = event {
            let handled = self.apply_external_edit_event(edit);
            return SftpEventEffect {
                handled,
                needs_refresh: false,
            };
        }
        let Some(tab_id) = event_tab_id(event) else {
            return SftpEventEffect::IGNORED;
        };
        let needs_refresh = matches!(
            event,
            SftpEvent::DeleteBatchComplete { .. } | SftpEvent::UploadBatchComplete { .. }
        );
        let Some(applied) = self.with_state_mut(tab_id, |state| {
            state.apply_delete_event(event) || state.apply_transfer_event(event)
        }) else {
            return SftpEventEffect::IGNORED;
        };
        if applied {
            (self.wake)();
        }
        SftpEventEffect {
            handled: applied,
            needs_refresh,
        }
    }
}

/// One download batch that is ready to run.
pub(super) struct DownloadBatch {
    /// The runtime the request runs on.
    pub(super) runtime: Handle,
    /// The state every drawer of the window shares.
    pub(super) shared: Arc<Mutex<Shared>>,
    /// Notifies the view that a change is ready to draw.
    pub(super) wake: SftpWake,
    /// The request that fetches the batch.
    pub(super) download: SftpDownloadPaths,
    /// The tab whose drawer asked for the download.
    pub(super) tab_id: String,
    /// The connection options the tab was opened with.
    pub(super) connection: PtyConnectionOptions,
    /// The remote files and folders to fetch.
    pub(super) remote_paths: Vec<String>,
    /// The local directory they land in.
    pub(super) local_parent_path: String,
    /// The policy the prompt chose, when there was one.
    pub(super) policy: Option<ConflictPolicy>,
    /// Refreshes the drop target once the batch ends, for a drag-out.
    pub(super) refresh_drop_folder: Option<SftpRefreshDropFolder>,
}

/// Registers a download batch's row and sends it under its policy.
pub(super) fn start_download_batch(batch: DownloadBatch) -> bool {
    let DownloadBatch {
        runtime,
        shared,
        wake,
        download,
        tab_id,
        connection,
        remote_paths,
        local_parent_path,
        policy,
        refresh_drop_folder,
    } = batch;
    let transfer_id = uuid::Uuid::new_v4().to_string();
    let file_name = download_batch_name(&remote_paths);
    let registered = {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        match shared.tabs.get_mut(&tab_id) {
            Some(state) => {
                state.checking_conflicts = false;
                state.register_transfer(SftpTransferItem {
                    id: transfer_id.clone(),
                    direction: SftpTransferDirection::Download,
                    file_name: file_name.clone(),
                    remote_path: local_parent_path.clone(),
                    transferred: 0,
                    total: 0,
                    status: SftpTransferStatus::Pending,
                    error: None,
                });
                true
            }
            None => false,
        }
    };
    if !registered {
        if let Some(refresh) = refresh_drop_folder {
            let directory = PathBuf::from(local_parent_path);
            runtime.spawn(async move {
                let _ = (refresh)(directory).await;
            });
        }
        return false;
    }
    emit(
        &shared,
        TransferLifecycleEvent::DownloadBatchStarted(DownloadBatchRegistration {
            id: transfer_id.clone(),
            tab_id: tab_id.clone(),
            display_name: file_name,
            remote_paths: remote_paths.clone(),
            local_parent_path: local_parent_path.clone(),
            conflict_policy: policy,
        }),
    );
    let refresh_directory = local_parent_path.clone();
    let request = SftpDownloadPathsRequest {
        tab_id: tab_id.clone(),
        connection,
        transfer_id: transfer_id.clone(),
        remote_paths,
        local_parent_path,
        conflict_policy: policy,
        skip_existing: None,
    };
    runtime.spawn(async move {
        let outcome = (download)(request).await;
        {
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(state) = shared.tabs.get_mut(&tab_id) {
                finish_download_row(state, &transfer_id, outcome.clone());
            }
        }
        emit(
            &shared,
            TransferLifecycleEvent::DownloadFinished {
                id: transfer_id,
                outcome,
            },
        );
        (wake)();
        if let Some(refresh) = refresh_drop_folder {
            let _ = (refresh)(PathBuf::from(&refresh_directory)).await;
        }
    });
    true
}

/// Runs one upload batch, lists the directory again and then reports the
/// batch's outcome.
async fn run_upload(
    shared: &Arc<Mutex<Shared>>,
    wake: &SftpWake,
    loader: &SftpDirectoryLoader,
    upload: &SftpUploadPaths,
    tab_id: &str,
    connection: PtyConnectionOptions,
    request: SftpUploadPathsRequest,
) {
    let outcome = (upload)(request).await;
    // The refresh clears the drawer's error, so the batch's outcome is applied
    // after it; a failed upload's message must outlive the new listing.
    refresh_after_transfer(loader, shared, tab_id, connection).await;
    finish_upload(shared, tab_id, outcome);
    (wake)();
}

/// Applies one upload batch's outcome to the drawer.
///
/// `useSftpUploads.ts` reports a finished batch only when it failed: a
/// success or a cancellation leaves the drawer's error and status notice
/// alone, while any failure raises the drawer's top error alert.
fn finish_upload(
    shared: &Mutex<Shared>,
    tab_id: &str,
    outcome: Result<SftpUploadBatchOutcome, String>,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    state.checking_conflicts = false;
    let error = match outcome {
        Ok(result) if result.cancelled => None,
        Ok(result) if result.failed > 0 => {
            Some(upload_failure_message(result.succeeded, result.failed))
        }
        Ok(_) => None,
        Err(error) => Some(error),
    };
    if let Some(error) = error {
        state.error = Some(error);
    }
}

/// Applies one single-file download's outcome to its row.
fn finish_download(
    shared: &Mutex<Shared>,
    tab_id: &str,
    transfer_id: &str,
    outcome: Result<(), String>,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    finish_download_row(state, transfer_id, outcome);
}

/// Marks one download row finished, failed or cancelled.
fn finish_download_row(
    state: &mut SftpDrawerState,
    transfer_id: &str,
    outcome: Result<(), String>,
) {
    let failure = match outcome {
        Ok(()) => None,
        Err(error) if error.to_lowercase().contains("cancelled") => {
            if let Some(item) = state
                .transfers
                .iter_mut()
                .find(|item| item.id == transfer_id)
            {
                item.status = SftpTransferStatus::Canceled;
                item.error = None;
            }
            return;
        }
        Err(error) => Some(error),
    };
    let mut completed = None;
    if let Some(item) = state
        .transfers
        .iter_mut()
        .find(|item| item.id == transfer_id)
    {
        match &failure {
            Some(error) => {
                item.status = SftpTransferStatus::Failed;
                item.error = Some(error.clone());
            }
            None => {
                item.status = SftpTransferStatus::Completed;
                item.transferred = item.total;
                item.error = None;
                completed = Some(item.file_name.clone());
            }
        }
    }
    match failure {
        Some(error) => {
            state.error = Some(error.clone());
            state.push_status_notice(SftpStatusNotice::error(error));
        }
        None => {
            if let Some(name) = completed {
                state.push_status_notice(SftpStatusNotice::info(download_success_message(&name)));
            }
        }
    }
}

/// Surfaces a cancellation the service refused.
fn fail_transfer(shared: &Mutex<Shared>, tab_id: &str, error: String) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    state.error = Some(error.clone());
    state.push_status_notice(SftpStatusNotice::error(error));
}

/// Lists the tab's directory again after a transfer finished.
async fn refresh_after_transfer(
    loader: &SftpDirectoryLoader,
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    connection: PtyConnectionOptions,
) {
    let request = {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        begin_refresh(&mut shared, tab_id)
    };
    let Some((generation, path)) = request else {
        return;
    };
    refresh_listing(loader, shared, tab_id, connection, generation, path).await;
}

/// Holds an upload behind the conflict prompt.
fn hold_upload(
    shared: &Mutex<Shared>,
    tab_id: &str,
    local_paths: Vec<String>,
    remote_base_path: String,
    report: ConflictReport,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    state.checking_conflicts = false;
    state.pending_transfer = Some(PendingTransfer::Upload {
        local_paths,
        remote_base_path,
    });
    state.open_conflict(SftpConflictDirection::Upload, report);
}

/// Holds a download behind the conflict prompt.
pub(super) fn hold_download(
    shared: &Mutex<Shared>,
    tab_id: &str,
    remote_paths: Vec<String>,
    local_parent_path: String,
    report: ConflictReport,
    refresh_drop_folder: bool,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    state.checking_conflicts = false;
    state.pending_transfer = Some(PendingTransfer::Download {
        remote_paths,
        local_parent_path,
        refresh_drop_folder,
    });
    state.open_conflict(SftpConflictDirection::Download, report);
}

/// Marks a conflict pre-flight as finished.
pub(super) fn stop_conflict_check(shared: &Mutex<Shared>, tab_id: &str) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(state) = shared.tabs.get_mut(tab_id) {
        state.checking_conflicts = false;
    }
}

/// Surfaces a failed conflict pre-flight without starting the transfer.
pub(super) fn fail_conflict_check(shared: &Mutex<Shared>, tab_id: &str, error: String) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    state.checking_conflicts = false;
    state.pending_transfer = None;
    state.error = Some(error.clone());
    state.push_status_notice(SftpStatusNotice::error(error));
}

/// The label a download batch shows before the service names its files.
fn download_batch_name(remote_paths: &[String]) -> String {
    match remote_paths {
        [path] => file_name_from_remote(path),
        paths => format!("{} items", paths.len()),
    }
}

/// The last path component of a remote path.
fn file_name_from_remote(path: &str) -> String {
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// The message an upload batch that left items behind reports.
fn upload_failure_message(succeeded: usize, failed: usize) -> String {
    if succeeded == 0 {
        format!("{failed} upload(s) failed")
    } else {
        format!("{succeeded} upload(s) succeeded, {failed} failed")
    }
}

/// The message a finished download reports.
fn download_success_message(name: &str) -> String {
    format!("Downloaded {name}.")
}

/// The tab an event names, for the events the drawer follows.
fn event_tab_id(event: &SftpEvent) -> Option<&str> {
    match event {
        SftpEvent::UploadBatchStart { tab_id, .. }
        | SftpEvent::UploadBatchComplete { tab_id, .. }
        | SftpEvent::UploadItemStart { tab_id, .. }
        | SftpEvent::UploadItemComplete { tab_id, .. }
        | SftpEvent::UploadProgress { tab_id, .. }
        | SftpEvent::DownloadProgress { tab_id, .. }
        | SftpEvent::DownloadItemStart { tab_id, .. }
        | SftpEvent::DownloadItemComplete { tab_id, .. }
        | SftpEvent::DownloadBatchComplete { tab_id, .. }
        | SftpEvent::DeleteBatchStart { tab_id, .. }
        | SftpEvent::DeleteProgress { tab_id, .. }
        | SftpEvent::DeleteBatchComplete { tab_id, .. } => Some(tab_id),
        SftpEvent::ExternalEditChanged(_) => None,
    }
}
