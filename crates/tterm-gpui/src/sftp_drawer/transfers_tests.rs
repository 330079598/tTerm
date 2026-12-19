//! Behaviour tests for the drawer's uploads, downloads, selection mode and
//! the events that finish them.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteBatchStartEvent, DeleteMethod,
};
use tterm_core::events::sftp::download::{DownloadItemCompleteEvent, DownloadProgressEvent};
use tterm_core::events::sftp::upload::{
    UploadBatchCompleteEvent, UploadBatchStartEvent, UploadItemCompleteEvent, UploadItemStartEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::internal::api::conflict::ConflictReport;

use super::controller::SftpDrawerController;
use super::dialog_state::{SftpConflictDirection, SftpDialogState};
use super::operations::{
    SftpCancelTransfer, SftpCancelTransferRequest, SftpCheckDownloadConflicts,
    SftpCheckDownloadConflictsRequest, SftpCheckUploadConflicts, SftpCheckUploadConflictsRequest,
    SftpDownloadFile, SftpDownloadFileRequest, SftpDownloadPaths, SftpDownloadPathsRequest,
    SftpOperations, SftpUploadBatchOutcome, SftpUploadPaths, SftpUploadPathsRequest,
};
use super::state::SftpDrawerState;
use super::test_support::{
    WAIT, entry, open_drawer, recording_loader, runtime, ssh_connection, wait_until, wake_channel,
};
use super::transfers::{SftpTransferDirection, SftpTransferItem, SftpTransferStatus};

/// The requests the mock transfer operations received.
#[derive(Default)]
struct TransferLog {
    upload_checks: Arc<Mutex<Vec<SftpCheckUploadConflictsRequest>>>,
    uploads: Arc<Mutex<Vec<SftpUploadPathsRequest>>>,
    download_checks: Arc<Mutex<Vec<SftpCheckDownloadConflictsRequest>>>,
    download_batches: Arc<Mutex<Vec<SftpDownloadPathsRequest>>>,
    downloads: Arc<Mutex<Vec<SftpDownloadFileRequest>>>,
    cancellations: Arc<Mutex<Vec<SftpCancelTransferRequest>>>,
}

impl TransferLog {
    fn uploads(&self) -> Vec<SftpUploadPathsRequest> {
        self.uploads.lock().expect("the request log").clone()
    }

    fn download_batches(&self) -> Vec<SftpDownloadPathsRequest> {
        self.download_batches
            .lock()
            .expect("the request log")
            .clone()
    }

    fn downloads(&self) -> Vec<SftpDownloadFileRequest> {
        self.downloads.lock().expect("the request log").clone()
    }

    fn cancellations(&self) -> Vec<SftpCancelTransferRequest> {
        self.cancellations.lock().expect("the request log").clone()
    }
}

/// The answers the mock transfer operations give.
#[derive(Clone)]
struct TransferResults {
    upload_check: Result<ConflictReport, String>,
    upload: Result<SftpUploadBatchOutcome, String>,
    download_check: Result<ConflictReport, String>,
    download_batch: Result<(), String>,
    download_file: Result<(), String>,
    cancel: Result<(), String>,
}

impl Default for TransferResults {
    fn default() -> Self {
        Self {
            upload_check: Ok(ConflictReport::default()),
            upload: Ok(SftpUploadBatchOutcome {
                cancelled: false,
                failed: 0,
                succeeded: 1,
            }),
            download_check: Ok(ConflictReport::default()),
            download_batch: Ok(()),
            download_file: Ok(()),
            cancel: Ok(()),
        }
    }
}

fn mock_operations(log: &TransferLog, results: &TransferResults) -> SftpOperations {
    let checks = Arc::clone(&log.upload_checks);
    let result = results.upload_check.clone();
    let check_upload_conflicts: SftpCheckUploadConflicts = Arc::new(move |request| {
        checks.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let uploads = Arc::clone(&log.uploads);
    let result = results.upload.clone();
    let upload_paths: SftpUploadPaths = Arc::new(move |request| {
        uploads.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let checks = Arc::clone(&log.download_checks);
    let result = results.download_check.clone();
    let check_download_conflicts: SftpCheckDownloadConflicts = Arc::new(move |request| {
        checks.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let batches = Arc::clone(&log.download_batches);
    let result = results.download_batch.clone();
    let download_paths: SftpDownloadPaths = Arc::new(move |request| {
        batches.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let downloads = Arc::clone(&log.downloads);
    let result = results.download_file.clone();
    let download_file: SftpDownloadFile = Arc::new(move |request| {
        downloads.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    let cancellations = Arc::clone(&log.cancellations);
    let result = results.cancel.clone();
    let cancel_transfer: SftpCancelTransfer = Arc::new(move |request| {
        cancellations.lock().expect("the request log").push(request);
        let result = result.clone();
        Box::pin(async move { result })
    });

    SftpOperations {
        check_upload_conflicts,
        upload_paths,
        check_download_conflicts,
        download_paths,
        download_file,
        cancel_transfer,
        ..SftpOperations::unavailable()
    }
}

/// A loaded drawer on an in-memory server, with the mock's log.
struct Fixture {
    controller: SftpDrawerController,
    notifications: Receiver<()>,
    requests: Arc<Mutex<Vec<Option<String>>>>,
    log: TransferLog,
    tab_id: String,
}

impl Fixture {
    fn new(runtime: &tokio::runtime::Runtime, results: &TransferResults) -> Self {
        let log = TransferLog::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let (wake, notifications) = wake_channel();
        let controller = SftpDrawerController::with_loader_and_operations(
            recording_loader(Arc::clone(&requests), "/home/user"),
            mock_operations(&log, results),
            runtime.handle().clone(),
            wake,
        );
        let tab_id = "gpui-transfers".to_owned();
        open_drawer(&controller, &tab_id, &notifications);
        Self {
            controller,
            notifications,
            requests,
            log,
            tab_id,
        }
    }

    fn wait(&self, done: impl Fn(&SftpDrawerState) -> bool) {
        wait_until(&self.controller, &self.tab_id, &self.notifications, done);
    }

    fn listing_requests(&self) -> usize {
        self.requests.lock().expect("the request log").len()
    }

    /// Waits until the drawer has listed its directory `count` times.
    fn wait_for_listings(&self, count: usize) {
        let deadline = Instant::now() + WAIT;
        while self.listing_requests() < count {
            assert!(
                Instant::now() < deadline,
                "the directory was not listed again"
            );
            let _ = self.notifications.recv_timeout(Duration::from_millis(20));
        }
    }
}

fn conflict_report(total: usize) -> ConflictReport {
    ConflictReport {
        total,
        file_count: total,
        conflicts: Vec::new(),
    }
}

fn is_upload_prompt(state: &SftpDrawerState) -> bool {
    matches!(
        state.dialog,
        SftpDialogState::Conflict {
            direction: SftpConflictDirection::Upload,
            ..
        }
    ) && state.pending_transfer.is_some()
}

#[test]
fn an_upload_without_conflicts_runs_at_once_and_lists_the_directory_again() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_upload(
        tab_id,
        ssh_connection(),
        vec!["/local/report.txt".to_owned()]
    ));
    fixture.wait_for_listings(2);
    fixture.wait(|state| !state.checking_conflicts && !state.loading);

    let uploads = fixture.log.uploads();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].local_paths, vec!["/local/report.txt".to_owned()]);
    assert_eq!(uploads[0].remote_base_path, "/home/user");
    assert_eq!(
        uploads[0].conflict_policy, None,
        "a clean destination uses the service's default policy"
    );
    assert!(
        controller
            .with_state(tab_id, |state| state.pending_transfer.is_none())
            .expect("the tab's drawer exists"),
        "nothing is left waiting for a prompt"
    );
}

#[test]
fn an_empty_upload_list_starts_nothing() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;

    assert!(!controller.start_upload(
        fixture.tab_id.as_str(),
        ssh_connection(),
        vec![String::new()]
    ));
    assert!(
        fixture.log.uploads().is_empty(),
        "no request leaves the drawer"
    );
    assert_eq!(fixture.listing_requests(), 1);
}

#[test]
fn an_upload_with_conflicts_waits_for_the_prompt_and_keeps_the_choice() {
    let runtime = runtime();
    let results = TransferResults {
        upload_check: Ok(conflict_report(2)),
        ..TransferResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_upload(
        tab_id,
        ssh_connection(),
        vec!["/local/report.txt".to_owned()]
    ));
    fixture.wait(is_upload_prompt);
    assert!(
        fixture.log.uploads().is_empty(),
        "a collision holds the transfer back"
    );

    assert!(controller.confirm_conflict_and_transfer(
        tab_id,
        ssh_connection(),
        Some(ConflictPolicy::Rename)
    ));
    fixture.wait_for_listings(2);

    let uploads = fixture.log.uploads();
    assert_eq!(uploads.len(), 1);
    assert_eq!(
        uploads[0].conflict_policy,
        Some(ConflictPolicy::Rename),
        "the batch runs under the policy the prompt chose"
    );
    fixture.wait(|state| {
        state.dialog.is_none()
            && state.pending_transfer.is_none()
            && state.last_conflict_policy == ConflictPolicy::Rename
    });
}

#[test]
fn cancelling_the_conflict_prompt_discards_the_transfer() {
    let runtime = runtime();
    let results = TransferResults {
        upload_check: Ok(conflict_report(1)),
        ..TransferResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_upload(
        tab_id,
        ssh_connection(),
        vec!["/local/report.txt".to_owned()]
    ));
    fixture.wait(is_upload_prompt);

    assert!(!controller.confirm_conflict_and_transfer(tab_id, ssh_connection(), None));
    assert!(
        fixture.log.uploads().is_empty(),
        "a cancelled prompt never uploads anything"
    );
    assert!(
        controller
            .with_state(tab_id, |state| state.pending_transfer.is_none()
                && state.dialog.is_none())
            .expect("the tab's drawer exists")
    );
}

#[test]
fn a_single_file_download_is_registered_and_sent() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_download_file(
        tab_id,
        ssh_connection(),
        "/home/user/report.txt".to_owned(),
        "/local/report.txt".to_owned()
    ));
    fixture.wait(|state| {
        state
            .transfers
            .first()
            .is_some_and(|item| item.status == SftpTransferStatus::Completed)
    });

    let downloads = fixture.log.downloads();
    assert_eq!(downloads.len(), 1);
    assert_eq!(downloads[0].remote_path, "/home/user/report.txt");
    assert_eq!(downloads[0].local_path, "/local/report.txt");
    let transfer = controller
        .with_state(tab_id, |state| state.transfers[0].clone())
        .expect("the tab's drawer exists");
    assert_eq!(transfer.id, downloads[0].transfer_id);
    assert_eq!(transfer.direction, SftpTransferDirection::Download);
    assert_eq!(transfer.file_name, "report.txt");
}

#[test]
fn a_download_with_conflicts_uses_the_chosen_policy() {
    let runtime = runtime();
    let results = TransferResults {
        download_check: Ok(conflict_report(1)),
        ..TransferResults::default()
    };
    let fixture = Fixture::new(&runtime, &results);
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_download_paths(
        tab_id,
        ssh_connection(),
        vec!["/home/user/reports".to_owned()],
        "/local".to_owned()
    ));
    fixture.wait(|state| {
        matches!(
            state.dialog,
            SftpDialogState::Conflict {
                direction: SftpConflictDirection::Download,
                ..
            }
        ) && state.pending_transfer.is_some()
    });
    assert!(
        fixture.log.download_batches().is_empty(),
        "a collision holds the batch back"
    );

    assert!(controller.confirm_conflict_and_transfer(
        tab_id,
        ssh_connection(),
        Some(ConflictPolicy::Skip)
    ));
    fixture.wait(|state| {
        !state.transfers.is_empty() && state.transfers.iter().all(|item| !item.status.is_active())
    });

    let batches = fixture.log.download_batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(
        batches[0].remote_paths,
        vec!["/home/user/reports".to_owned()]
    );
    assert_eq!(batches[0].local_parent_path, "/local");
    assert_eq!(
        batches[0].conflict_policy,
        Some(ConflictPolicy::Skip),
        "the batch runs under the policy the prompt chose"
    );
}

#[test]
fn a_clean_download_batch_runs_without_a_prompt() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(controller.start_download_paths(
        tab_id,
        ssh_connection(),
        vec!["/home/user/a.txt".to_owned(), "/home/user/b.txt".to_owned()],
        "/local".to_owned()
    ));
    fixture.wait(|state| {
        !state.transfers.is_empty() && state.transfers.iter().all(|item| !item.status.is_active())
    });

    let batches = fixture.log.download_batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].conflict_policy, None);
    assert!(
        controller
            .with_state(tab_id, |state| state.dialog.is_none())
            .expect("the tab's drawer exists")
    );
}

#[test]
fn cancelling_a_transfer_asks_the_service_and_the_event_marks_it_canceled() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();
    let id = "upload-1".to_owned();

    assert!(
        controller
            .handle_sftp_event(&upload_item_start(tab_id, &id))
            .handled
    );
    assert!(controller.cancel_transfer(tab_id, &id));
    let deadline = Instant::now() + WAIT;
    while fixture.log.cancellations().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the cancellation never reached the service"
        );
        let _ = fixture
            .notifications
            .recv_timeout(Duration::from_millis(20));
    }
    assert_eq!(fixture.log.cancellations()[0].transfer_id, id);

    let cancelled = SftpEvent::UploadItemComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: id.clone(),
            error: None,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            cancelled: true,
            success: false,
            skipped: false,
        },
    };
    assert!(controller.handle_sftp_event(&cancelled).handled);
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.transfer(&id).map(|item| item.status))
            .expect("the tab's drawer exists"),
        Some(SftpTransferStatus::Canceled)
    );
}

#[test]
fn a_queued_upload_item_start_replaces_its_row_when_the_upload_begins() {
    let mut state = SftpDrawerState::default();

    let mut queued = upload_item_start("tab", "transfer-1");
    if let SftpEvent::UploadItemStart { payload, .. } = &mut queued {
        payload.queued = true;
    }
    assert!(state.apply_transfer_event(&queued));
    assert_eq!(
        state.transfer("transfer-1").map(|row| row.status),
        Some(SftpTransferStatus::Pending)
    );

    let started = upload_item_start("tab", "transfer-1");
    assert!(state.apply_transfer_event(&started));

    assert_eq!(state.transfers.len(), 1);
    assert_eq!(
        state.transfer("transfer-1").map(|row| row.status),
        Some(SftpTransferStatus::Transferring)
    );
}

#[test]
fn a_download_progress_event_advances_its_row_and_completion_finishes_it() {
    let mut state = SftpDrawerState::default();
    let id = "download-1";
    state.register_transfer(SftpTransferItem {
        id: id.to_owned(),
        direction: SftpTransferDirection::Download,
        file_name: "report.txt".to_owned(),
        remote_path: "/home/user/report.txt".to_owned(),
        transferred: 0,
        total: 0,
        status: SftpTransferStatus::Pending,
        error: None,
    });

    assert!(state.apply_transfer_event(&download_progress(id, 40, 100)));
    let item = state.transfer(id).expect("the registered row");
    assert_eq!(item.transferred, 40);
    assert_eq!(item.total, 100);
    assert_eq!(item.status, SftpTransferStatus::Transferring);
    assert!(state.has_active_transfers());

    assert!(state.apply_transfer_event(&download_complete(id, true, false, None)));
    let item = state.transfer(id).expect("the registered row");
    assert_eq!(item.status, SftpTransferStatus::Completed);
    assert_eq!(item.transferred, 100);
    assert!(!state.has_active_transfers());
}

#[test]
fn clearing_finished_transfers_keeps_the_running_ones() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    assert!(
        controller
            .handle_sftp_event(&upload_item_start(tab_id, "running"))
            .handled
    );
    controller.with_state_mut(tab_id, |state| {
        state.register_transfer(SftpTransferItem {
            id: "finished".to_owned(),
            direction: SftpTransferDirection::Download,
            file_name: "done.txt".to_owned(),
            remote_path: "/home/user/done.txt".to_owned(),
            transferred: 3,
            total: 3,
            status: SftpTransferStatus::Completed,
            error: None,
        });
    });
    controller.clear_finished_transfers(tab_id);

    let ids = controller
        .with_state(tab_id, |state| {
            state
                .transfers
                .iter()
                .map(|item| item.id.clone())
                .collect::<Vec<_>>()
        })
        .expect("the tab's drawer exists");
    assert_eq!(ids, vec!["running".to_owned()]);
}

#[test]
fn a_finished_upload_batch_asks_the_view_to_refresh() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    let start = SftpEvent::UploadBatchStart {
        tab_id: tab_id.to_owned(),
        payload: UploadBatchStartEvent {
            batch_id: "batch-1".to_owned(),
            display_name: "reports".to_owned(),
            local_path: "/local/reports".to_owned(),
            local_paths: vec!["/local/reports".to_owned()],
            remote_base_path: "/home/user".to_owned(),
            conflict_policy: ConflictPolicy::Overwrite,
        },
    };
    assert!(controller.handle_sftp_event(&start).handled);

    let finished = SftpEvent::UploadBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadBatchCompleteEvent {
            batch_id: "batch-1".to_owned(),
            cancelled: false,
            error: None,
            failed: 0,
            succeeded: 1,
        },
    };
    let effect = controller.handle_sftp_event(&finished);
    assert!(effect.handled);
    assert!(
        effect.needs_refresh,
        "a finished upload lists the directory again"
    );
    assert_eq!(
        controller
            .with_state(tab_id, |state| state
                .transfer("batch-1")
                .map(|item| item.status))
            .expect("the tab's drawer exists"),
        Some(SftpTransferStatus::Completed)
    );
}

#[test]
fn a_finished_deletion_always_asks_for_a_refresh() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    let complete = SftpEvent::DeleteBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: "batch-1".to_owned(),
            cancelled: false,
            deleted_directories: 1,
            deleted_files: 1,
            error: Some("Permission denied".to_owned()),
            failed: 1,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 2,
            total_files: 1,
            total_truncated: false,
        },
    };
    let effect = controller.handle_sftp_event(&complete);
    assert!(
        effect.needs_refresh,
        "a deletion that failed still lists the directory again"
    );
}

#[test]
fn selection_mode_selects_all_rows_and_exits_cleanly() {
    let mut state = loaded_state();
    state.select_all();

    assert!(state.selection_mode);
    assert_eq!(state.selection.len(), state.visible_entries.len());
    assert!(state.selected_path().is_some());

    state.exit_selection_mode();
    assert!(!state.selection_mode);
    assert!(state.selection.is_empty());
    assert!(state.context_menu.is_none());

    state.toggle_selection_mode();
    assert!(state.selection_mode);
    state.toggle_selection_mode();
    assert!(!state.selection_mode);
}

#[test]
fn navigating_away_leaves_selection_mode_and_a_refresh_keeps_it() {
    let mut state = loaded_state();
    state.select_all();
    assert!(state.selection_mode);

    load_listing(&mut state, "/home/user", None);
    assert!(
        state.selection_mode,
        "listing the same directory again keeps selection mode"
    );

    load_listing(&mut state, "/var/log", None);
    assert!(
        !state.selection_mode,
        "another directory leaves selection mode"
    );
    assert!(state.selection.is_empty());
}

#[test]
fn the_controller_exposes_every_selection_mode_transition() {
    let runtime = runtime();
    let fixture = Fixture::new(&runtime, &TransferResults::default());
    let controller = &fixture.controller;
    let tab_id = fixture.tab_id.as_str();

    controller.enter_selection_mode(tab_id);
    assert!(in_selection_mode(controller, tab_id, true));

    controller.exit_selection_mode(tab_id);
    assert!(in_selection_mode(controller, tab_id, false));

    controller.toggle_selection_mode(tab_id);
    assert!(in_selection_mode(controller, tab_id, true));
    controller.toggle_selection_mode(tab_id);
    assert!(in_selection_mode(controller, tab_id, false));

    controller.select_all(tab_id);
    assert!(in_selection_mode(controller, tab_id, true));
    assert!(
        controller
            .with_state(tab_id, |state| state.selection.len())
            .expect("the tab's drawer exists")
            > 0
    );
}

fn in_selection_mode(controller: &SftpDrawerController, tab_id: &str, expected: bool) -> bool {
    controller
        .with_state(tab_id, |state| state.selection_mode)
        .expect("the tab's drawer exists")
        == expected
}

/// A drawer showing the three rows of the recording loader.
fn loaded_state() -> SftpDrawerState {
    let mut state = SftpDrawerState::default();
    let generation = state.begin_load(None);
    let path = "/home/user";
    assert!(state.apply_listing(
        generation,
        super::test_support::listing(
            path,
            Some("/home"),
            vec![
                entry(path, "sub", true),
                entry(path, "keep.txt", false),
                entry(path, ".env", false),
            ],
        ),
    ));
    state
}

fn load_listing(state: &mut SftpDrawerState, path: &str, history_target: Option<i32>) {
    let generation = state.begin_load(history_target);
    assert!(state.apply_listing(
        generation,
        super::test_support::listing(path, Some("/home"), vec![entry(path, "keep.txt", false)],),
    ));
}

fn upload_item_start(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: tab_id.to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: None,
            file_name: "report.txt".to_owned(),
            file_size: 100,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            queued: false,
            queued_request: None,
        },
    }
}

fn download_progress(transfer_id: &str, transferred: u64, total: u64) -> SftpEvent {
    SftpEvent::DownloadProgress {
        tab_id: "tab".to_owned(),
        payload: DownloadProgressEvent {
            transfer_id: transfer_id.to_owned(),
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            transferred,
            total,
            progress: 40,
            resumed_from: 0,
            parallelism: 1,
            completed_chunks: 1,
            chunk_count: 3,
        },
    }
}

fn download_complete(
    transfer_id: &str,
    success: bool,
    cancelled: bool,
    error: Option<&str>,
) -> SftpEvent {
    SftpEvent::DownloadItemComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: error.map(str::to_owned),
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            cancelled,
            success,
            skipped: false,
        },
    }
}

#[test]
fn a_successful_command_deletion_reports_its_count_and_hint() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&delete_start("batch-1", DeleteMethod::Command)));
    assert!(state.apply_delete_event(&delete_complete("batch-1", DeleteMethod::Command, 0, None)));

    let notice = state
        .status_notice
        .expect("the finished batch reports itself");
    assert!(!notice.is_error);
    assert_eq!(
        notice.message,
        "Deleted 3 item(s). Used remote command delete for a large folder."
    );
}

#[test]
fn a_failed_deletion_reports_an_error_notice() {
    let mut state = SftpDrawerState::default();
    assert!(state.apply_delete_event(&delete_start("batch-1", DeleteMethod::Sftp)));
    assert!(state.apply_delete_event(&delete_complete(
        "batch-1",
        DeleteMethod::Sftp,
        2,
        Some("Permission denied")
    )));

    let notice = state
        .status_notice
        .expect("the failed batch reports itself");
    assert!(notice.is_error);
    assert_eq!(notice.message, "Permission denied");
    assert_eq!(state.error.as_deref(), Some("Permission denied"));
}

fn delete_start(batch_id: &str, method: DeleteMethod) -> SftpEvent {
    SftpEvent::DeleteBatchStart {
        tab_id: "tab".to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: batch_id.to_owned(),
            entries: vec!["sub".to_owned()],
            method,
            total_directories: 1,
            total_entries: 3,
            total_files: 2,
            total_truncated: false,
        },
    }
}

fn delete_complete(
    batch_id: &str,
    method: DeleteMethod,
    failed: usize,
    error: Option<&str>,
) -> SftpEvent {
    SftpEvent::DeleteBatchComplete {
        tab_id: "tab".to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled: false,
            deleted_directories: 1,
            deleted_files: 2,
            error: error.map(str::to_owned),
            failed,
            method,
            total_directories: 1,
            total_entries: 3,
            total_files: 2,
            total_truncated: false,
        },
    }
}
