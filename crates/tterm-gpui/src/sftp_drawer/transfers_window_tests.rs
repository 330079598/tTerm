//! The drawer's uploads, downloads and status notice over a live workspace
//! window.
//!
//! Upload and download progress belongs to the window-level transfer manager,
//! so these tests also assert that the drawer renders no list of its own.
//!
//! Every picker is answered from memory and every request is logged by the
//! mock operations the parent module installs, so no test opens a socket and
//! no test writes anywhere. The pickers themselves are the production ones:
//! the platform's prompt is what `simulate_path_prompt_response` answers.

use std::path::PathBuf;
use std::sync::{Arc, PoisonError};

use gpui_kit::{MouseButton, TestAppContext, point, px};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{DeleteBatchStartEvent, DeleteMethod};
use tterm_core::events::sftp::download::{
    DownloadBatchCompleteEvent, DownloadItemCompleteEvent, DownloadItemStartEvent,
    DownloadProgressEvent,
};
use tterm_core::events::sftp::upload::{
    UploadBatchCompleteEvent, UploadItemCompleteEvent, UploadItemProgressEvent,
    UploadItemStartEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_ui::components::toast::ToastVariant;

use super::{
    BATCH_ID, Harness, MockSftp, START_DIR, complete_event, file, folder, select_all_chord,
    small_preview,
};
use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::dialogs::CONFLICT_DIALOG_ID;
use crate::sftp_drawer::header::{
    DELETE_SELECTED_ID, DOWNLOAD_SELECTED_ID, SELECTION_MODE_ID, UPLOAD_FILES_ID, UPLOAD_FOLDER_ID,
};
use crate::sftp_drawer::operations::{SftpUploadBatchOutcome, SftpUploadPaths};
use crate::sftp_drawer::panel::DRAWER_ID;
use crate::sftp_drawer::search_status::ERROR_ALERT_ID;
use crate::sftp_drawer::table::LIST_ID;
use crate::sftp_drawer::transfers::SftpTransferStatus;

fn conflicts() -> ConflictReport {
    ConflictReport {
        total: 1,
        file_count: 1,
        conflicts: vec![TransferConflict {
            source_path: "/local/report.txt".to_owned(),
            target_path: "/home/user/report.txt".to_owned(),
            source_size: 10,
            source_mtime: Some(200),
            target_size: 20,
            target_mtime: Some(100),
            target_is_dir: false,
        }],
    }
}

fn upload_start(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: tab_id.to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: None,
            file_name: "report.txt".to_owned(),
            file_size: 1024,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            queued: false,
            queued_request: None,
        },
    }
}

fn upload_progress(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadProgress {
        tab_id: tab_id.to_owned(),
        payload: UploadItemProgressEvent {
            transfer_id: transfer_id.to_owned(),
            local_path: "/local/report.txt".to_owned(),
            transferred: 512,
            total: 1024,
            progress: 50,
            resumed_from: 0,
            parallelism: 1,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn upload_item_complete(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: None,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            cancelled: false,
            success: true,
            skipped: false,
        },
    }
}

fn upload_batch_complete(tab_id: &str) -> SftpEvent {
    SftpEvent::UploadBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: UploadBatchCompleteEvent {
            batch_id: "upload-batch-1".to_owned(),
            cancelled: false,
            error: None,
            failed: 0,
            succeeded: 1,
        },
    }
}

fn download_start(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::DownloadItemStart {
        tab_id: tab_id.to_owned(),
        payload: DownloadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: "download-batch-1".to_owned(),
            file_name: "report.txt".to_owned(),
            file_size: 1024,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
        },
    }
}

fn download_progress(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::DownloadProgress {
        tab_id: tab_id.to_owned(),
        payload: DownloadProgressEvent {
            transfer_id: transfer_id.to_owned(),
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            transferred: 768,
            total: 1024,
            progress: 75,
            resumed_from: 0,
            parallelism: 1,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn download_canceled(tab_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::DownloadItemComplete {
        tab_id: tab_id.to_owned(),
        payload: DownloadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: None,
            local_path: "/local/report.txt".to_owned(),
            remote_path: "/home/user/report.txt".to_owned(),
            cancelled: true,
            success: false,
            skipped: false,
        },
    }
}

fn download_batch_complete(tab_id: &str) -> SftpEvent {
    SftpEvent::DownloadBatchComplete {
        tab_id: tab_id.to_owned(),
        payload: DownloadBatchCompleteEvent {
            batch_id: "download-batch-1".to_owned(),
            cancelled: false,
            error: None,
            transferred: 1024,
            total: 1024,
            skipped: 0,
            resumed: 0,
        },
    }
}

fn emit(harness: &mut Harness<'_>, event: SftpEvent) {
    harness.update(|workspace, _, cx| {
        workspace.handle_sftp_event(&event, cx);
    });
    harness.render();
}

/// Clicks the empty space under the last row of the list.
fn click_below_rows(harness: &mut Harness<'_>) {
    let bounds = harness.bounds(LIST_ID).expect("the list is laid out");
    let target = point(
        bounds.origin.x + px(40.0),
        bounds.origin.y + bounds.size.height - px(12.0),
    );
    harness
        .visual
        .simulate_mouse_down(target, MouseButton::Left, Default::default());
    harness
        .visual
        .simulate_mouse_up(target, MouseButton::Left, Default::default());
    harness.render();
}

fn start_upload(harness: &mut Harness<'_>, paths: Vec<String>) {
    let drawer = harness.drawer();
    harness.visual.update(|_, cx| {
        drawer.update(cx, |drawer, cx| {
            drawer.start_upload_paths(paths, cx);
        });
    });
}

/// Answers the window's upload requests with `outcome`.
///
/// The parent module's mock always succeeds, so a failure test swaps only its
/// upload request and keeps the rest of the operation log.
fn set_upload_outcome(harness: &mut Harness<'_>, outcome: Result<SftpUploadBatchOutcome, String>) {
    let log = Arc::clone(&harness.ops.log);
    let upload_paths: SftpUploadPaths = Arc::new(move |request| {
        log.uploads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(request);
        let outcome = outcome.clone();
        Box::pin(async move { outcome })
    });
    let mut operations = harness.ops.operations.clone();
    operations.upload_paths = upload_paths;
    harness.controller().set_operations(operations);
}

/// Asserts the drawer reports nothing about a finished upload.
fn assert_no_upload_report(harness: &mut Harness<'_>, tab_id: &str) {
    assert_eq!(
        harness.state(tab_id, |state| (
            state.status_notice.is_some(),
            state.error.clone()
        )),
        Some((false, None)),
        "a finished upload reports nothing"
    );
    assert!(!harness.shown("sftp-status-notice"));
    assert!(!harness.shown(ERROR_ALERT_ID));
    assert!(
        harness.toasts().is_empty(),
        "a finished upload pushes no toast"
    );
}

/// Asserts the drawer shows no trace of the transfer bar it used to render.
///
/// The window-level transfer manager owns upload and download progress, so a
/// second list in the drawer would show the same bytes twice.
fn assert_drawer_has_no_transfer_bar(harness: &mut Harness<'_>, transfer_id: &str) {
    for id in [
        "sftp-transfer-bar".to_owned(),
        "sftp-transfer-checking".to_owned(),
        "sftp-transfer-row-0".to_owned(),
        "sftp-transfer-clear".to_owned(),
        format!("sftp-transfer-cancel-{transfer_id}"),
    ] {
        assert!(!harness.shown(&id), "the drawer must not render {id}");
    }
}

#[gpui_kit::test]
fn selection_mode_checks_rows_selects_all_and_escape_leaves_it(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
            file(START_DIR, "c.txt", 3),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(true)
    );
    assert!(harness.shown("sftp-row-check-0"));

    assert!(harness.click_row(&tab_id, "a.txt"));
    assert_eq!(harness.selection(&tab_id), ["/home/user/a.txt"]);
    assert!(harness.click_row(&tab_id, "b.txt"));
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt", "/home/user/b.txt"],
        "a plain click adds the row in selection mode"
    );
    assert!(harness.click_row(&tab_id, "b.txt"));
    assert_eq!(
        harness.selection(&tab_id),
        ["/home/user/a.txt"],
        "clicking a checked row clears it again"
    );

    harness.press(&select_all_chord());
    assert_eq!(harness.selection(&tab_id).len(), 3);
    assert!(
        harness.state(&tab_id, |state| state.selection_mode) == Some(true),
        "the chord keeps selection mode on"
    );

    // A click that misses every row clears the selection and leaves the mode.
    click_below_rows(&mut harness);
    assert!(harness.selection(&tab_id).is_empty());
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(false)
    );

    // Escape leaves selection mode without closing the drawer or moving the
    // keyboard to the pane.
    assert!(harness.click(SELECTION_MODE_ID));
    assert!(harness.click_row(&tab_id, "c.txt"));
    harness.press("escape");
    assert_eq!(
        harness.state(&tab_id, |state| state.selection_mode),
        Some(false)
    );
    assert!(harness.selection(&tab_id).is_empty());
    assert!(harness.shown(DRAWER_ID));
    assert!(
        harness.drawer_focused(),
        "Escape leaves the keyboard in the drawer"
    );
}

#[gpui_kit::test]
fn an_upload_starts_at_once_when_nothing_collides(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = harness.fetch_count();

    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until("the upload pre-flight", |harness| {
        !harness.ops.log.upload_checks().is_empty()
    });
    let checks = harness.ops.log.upload_checks();
    assert_eq!(checks[0].remote_base_path, START_DIR);
    harness.wait_until("the upload", |harness| {
        !harness.ops.log.uploads().is_empty()
    });
    let uploads = harness.ops.log.uploads();
    assert_eq!(uploads[0].local_paths, ["/local/report.txt"]);
    assert_eq!(uploads[0].remote_base_path, START_DIR);
    assert_eq!(
        uploads[0].conflict_policy, None,
        "a clean destination runs the batch without a policy"
    );
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
    });
    assert_eq!(
        harness.state(&tab_id, |state| state.checking_conflicts),
        Some(false)
    );
    assert_no_upload_report(&mut harness, &tab_id);
}

#[gpui_kit::test]
fn an_upload_the_user_cancelled_reports_nothing(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = harness.fetch_count();
    set_upload_outcome(
        &mut harness,
        Ok(SftpUploadBatchOutcome {
            cancelled: true,
            failed: 0,
            succeeded: 0,
        }),
    );

    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until(
        "the cancelled upload to list the directory again",
        |harness| harness.fetch_count() > fetches,
    );

    assert_no_upload_report(&mut harness, &tab_id);
}

#[gpui_kit::test]
fn a_failed_upload_raises_the_top_error_and_no_status_notice(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    set_upload_outcome(
        &mut harness,
        Ok(SftpUploadBatchOutcome {
            cancelled: false,
            failed: 1,
            succeeded: 0,
        }),
    );

    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until("the failed upload's error", |harness| {
        harness
            .state(&tab_id, |state| state.error.is_some())
            .unwrap_or(false)
    });

    assert_eq!(
        harness.state(&tab_id, |state| state.error.clone()),
        Some(Some("1 upload(s) failed".to_owned())),
        "an upload nobody transferred says so in the top error"
    );
    assert_eq!(
        harness.state(&tab_id, |state| state.status_notice.is_none()),
        Some(true),
        "a failed upload uses the top error, not a toast"
    );
    assert!(harness.shown(ERROR_ALERT_ID));
    assert!(!harness.shown("sftp-status-notice"));
    assert!(
        harness.toasts().is_empty(),
        "a failed upload pushes no toast"
    );

    // A partial failure names what landed and what did not.
    set_upload_outcome(
        &mut harness,
        Ok(SftpUploadBatchOutcome {
            cancelled: false,
            failed: 1,
            succeeded: 1,
        }),
    );
    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until("the partial failure's error", |harness| {
        harness
            .state(&tab_id, |state| {
                state.error.as_deref() == Some("1 upload(s) succeeded, 1 failed")
            })
            .unwrap_or(false)
    });

    assert_eq!(
        harness.state(&tab_id, |state| state.error.clone()),
        Some(Some("1 upload(s) succeeded, 1 failed".to_owned())),
        "a partial failure names what landed and what did not"
    );

    assert_eq!(
        harness.state(&tab_id, |state| state.status_notice.is_none()),
        Some(true),
        "a partial failure also stays at the top"
    );
    assert!(harness.shown(ERROR_ALERT_ID));
    assert!(!harness.shown("sftp-status-notice"));
    assert!(
        harness.toasts().is_empty(),
        "a partial failure pushes no toast"
    );
}

#[gpui_kit::test]
fn a_conflicting_upload_waits_for_the_prompt_and_uses_its_policy(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "report.txt", 20)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    harness
        .ops
        .log
        .set_reports(conflicts(), ConflictReport::default());

    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until("the conflict prompt", |harness| {
        matches!(harness.dialog(&tab_id), SftpDialogState::Conflict { .. })
    });
    assert!(harness.shown(CONFLICT_DIALOG_ID));
    assert!(
        harness.ops.log.uploads().is_empty(),
        "the batch waits for the prompt"
    );

    assert!(harness.click("sftp-conflict-policy-rename"));
    assert!(harness.click("sftp-conflict-continue"));
    harness.wait_until("the upload under the chosen policy", |harness| {
        !harness.ops.log.uploads().is_empty()
    });
    let uploads = harness.ops.log.uploads();
    assert_eq!(uploads[0].conflict_policy, Some(ConflictPolicy::Rename));

    // The service's own progress events update the controller's transfer
    // state, which the window's transfer manager reads. The drawer renders
    // no list of its own.
    emit(&mut harness, upload_start(&tab_id, "upload-1"));
    emit(&mut harness, upload_progress(&tab_id, "upload-1"));
    assert_drawer_has_no_transfer_bar(&mut harness, "upload-1");
    assert_eq!(
        harness.state(&tab_id, |state| {
            state
                .transfers
                .first()
                .map(|item| (item.transferred, item.total, item.status))
        }),
        Some(Some((512, 1024, SftpTransferStatus::Transferring)))
    );

    emit(&mut harness, upload_item_complete(&tab_id, "upload-1"));
    emit(&mut harness, upload_batch_complete(&tab_id));
    harness.render();
    assert_eq!(
        harness.state(&tab_id, |state| {
            state.transfers.first().map(|item| item.status)
        }),
        Some(Some(SftpTransferStatus::Completed))
    );
    assert_drawer_has_no_transfer_bar(&mut harness, "upload-1");
}

#[gpui_kit::test]
fn the_context_menu_downloads_one_file_through_the_save_dialog(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "notes.txt", 7)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.right_click_row(&tab_id, "notes.txt"));
    // Copy Full Path is first and Download is second.
    harness.activate_menu_row(1);
    assert!(
        harness.visual.did_prompt_for_new_path(),
        "one file asks where to save it"
    );
    harness
        .visual
        .simulate_new_path_selection(|_directory| Some(PathBuf::from("/local/notes.txt")));
    harness.wait_until("the single-file download", |harness| {
        !harness.ops.log.download_files().is_empty()
    });
    let downloads = harness.ops.log.download_files();
    assert_eq!(downloads[0].remote_path, "/home/user/notes.txt");
    assert_eq!(downloads[0].local_path, "/local/notes.txt");
    assert_eq!(downloads[0].tab_id, tab_id);
}

#[gpui_kit::test]
fn folder_and_multi_row_downloads_check_conflicts_and_apply_the_policy(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            folder(START_DIR, "docs"),
            file(START_DIR, "a.txt", 1),
            file(START_DIR, "b.txt", 2),
        ],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    harness
        .ops
        .log
        .set_reports(ConflictReport::default(), conflicts());

    // One folder takes the folder picker, checks the destination and asks
    // about the file it would replace. A folder offers Open in Terminal second,
    // so Download is two rows down.
    assert!(harness.click_row(&tab_id, "docs"));
    assert!(harness.right_click_row(&tab_id, "docs"));
    harness.activate_menu_row(2);
    assert!(
        harness.visual.did_prompt_for_paths(),
        "a folder asks which local folder should hold it"
    );
    harness.visual.simulate_path_prompt_response(|options| {
        assert!(!options.files, "a download destination is a folder");
        assert!(options.directories);
        assert!(!options.multiple, "one folder is enough");
        Some(vec![PathBuf::from("/local/downloads")])
    });
    harness.wait_until("the download pre-flight", |harness| {
        !harness.ops.log.download_checks().is_empty()
    });
    harness.wait_until("the conflict prompt", |harness| {
        matches!(harness.dialog(&tab_id), SftpDialogState::Conflict { .. })
    });
    assert!(harness.click("sftp-conflict-policy-skip"));
    assert!(harness.click("sftp-conflict-continue"));
    harness.wait_until("the download batch", |harness| {
        !harness.ops.log.download_batches().is_empty()
    });
    let batches = harness.ops.log.download_batches();
    assert_eq!(batches[0].remote_paths, ["/home/user/docs"]);
    assert_eq!(batches[0].local_parent_path, "/local/downloads");
    assert_eq!(batches[0].conflict_policy, Some(ConflictPolicy::Skip));

    // Two rows land in one folder as a single batch, under its own policy.
    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.click_row_with(&tab_id, "b.txt", super::shift()));
    assert_eq!(harness.selection(&tab_id).len(), 2);
    assert!(harness.right_click_row(&tab_id, "b.txt"));
    harness.activate_menu_row(1);
    assert!(harness.visual.did_prompt_for_paths());
    harness
        .visual
        .simulate_path_prompt_response(|_options| Some(vec![PathBuf::from("/local/batch")]));
    harness.wait_until("the second conflict prompt", |harness| {
        matches!(harness.dialog(&tab_id), SftpDialogState::Conflict { .. })
    });
    assert!(harness.click("sftp-conflict-policy-overwrite"));
    assert!(harness.click("sftp-conflict-continue"));
    harness.wait_until("the second download batch", |harness| {
        harness.ops.log.download_batches().len() > 1
    });
    let batches = harness.ops.log.download_batches();
    assert_eq!(
        batches[1].remote_paths,
        ["/home/user/a.txt", "/home/user/b.txt"]
    );
    assert_eq!(batches[1].local_parent_path, "/local/batch");
    assert_eq!(batches[1].conflict_policy, Some(ConflictPolicy::Overwrite));
}

#[gpui_kit::test]
fn an_upload_keeps_its_progress_in_the_controller_not_the_drawer(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    start_upload(&mut harness, vec!["/local/report.txt".to_owned()]);
    harness.wait_until("the upload", |harness| {
        !harness.ops.log.uploads().is_empty()
    });
    emit(&mut harness, upload_start(&tab_id, "upload-1"));
    emit(&mut harness, upload_progress(&tab_id, "upload-1"));

    assert_drawer_has_no_transfer_bar(&mut harness, "upload-1");
    assert_eq!(
        harness.state(&tab_id, |state| {
            state
                .transfers
                .first()
                .map(|item| (item.file_name.clone(), item.transferred, item.total))
        }),
        Some(Some(("report.txt".to_owned(), 512, 1024)))
    );
}

#[gpui_kit::test]
fn a_download_progresses_through_the_controller_without_a_drawer_bar(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "report.txt", 1024)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let transfer_id = "download-1";

    emit(&mut harness, download_start(&tab_id, transfer_id));
    emit(&mut harness, download_progress(&tab_id, transfer_id));
    assert_drawer_has_no_transfer_bar(&mut harness, transfer_id);
    assert_eq!(
        harness.state(&tab_id, |state| {
            state
                .transfers
                .first()
                .map(|item| (item.transferred, item.total))
        }),
        Some(Some((768, 1024)))
    );

    // The transfer manager's panel cancels through the controller, which the
    // drawer's removed bar used to forward to.
    let controller = harness.controller();
    assert!(controller.cancel_transfer(&tab_id, transfer_id));
    harness.wait_until("the cancellation request", |harness| {
        !harness.ops.log.cancellations().is_empty()
    });
    assert_eq!(harness.ops.log.cancellations()[0].transfer_id, transfer_id);

    // The service's own completion is what turns the row cancelled.
    emit(&mut harness, download_canceled(&tab_id, transfer_id));
    assert_eq!(
        harness.state(&tab_id, |state| {
            state.transfers.first().map(|item| item.status)
        }),
        Some(Some(SftpTransferStatus::Canceled))
    );
    assert_drawer_has_no_transfer_bar(&mut harness, transfer_id);

    harness.controller().clear_finished_transfers(&tab_id);
    assert_eq!(
        harness.state(&tab_id, |state| state.transfers.len()),
        Some(0)
    );
    assert_drawer_has_no_transfer_bar(&mut harness, transfer_id);
}

#[gpui_kit::test]
fn a_finished_deletion_refreshes_and_reports_a_dismissible_notice(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let fetches = harness.fetch_count();

    emit(
        &mut harness,
        SftpEvent::DeleteBatchStart {
            tab_id: tab_id.clone(),
            payload: DeleteBatchStartEvent {
                batch_id: BATCH_ID.to_owned(),
                entries: vec!["/home/user/a.txt".to_owned()],
                method: DeleteMethod::Sftp,
                total_directories: 0,
                total_entries: 1,
                total_files: 1,
                total_truncated: false,
            },
        },
    );
    emit(&mut harness, complete_event(&tab_id));
    harness.wait_until("the directory to be listed again", |harness| {
        harness.fetch_count() > fetches
            && harness
                .state(&tab_id, |state| !state.loading)
                .unwrap_or(false)
    });
    assert!(!harness.shown("sftp-status-notice"));
    let toasts = harness.toasts();
    let toast = toasts
        .first()
        .expect("the finished deletion reports itself in the window's toast stack");
    assert_eq!(toast.item.variant, ToastVariant::Default);
    assert_eq!(toast.item.title, "Deleted 2 items.");
    assert_eq!(toast.item.description, None);
    assert!(harness.click(&format!("toast-dismiss-{}", toast.item.id)));
    assert!(
        harness.toasts().is_empty(),
        "the deletion's toast closes from its own button"
    );
}

#[gpui_kit::test]
fn the_delete_selection_button_acts_on_the_checked_rows(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.click(DELETE_SELECTED_ID));
    match harness.dialog(&tab_id) {
        SftpDialogState::Delete { entries, .. } => {
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].name, "a.txt");
        }
        other => panic!("expected the delete confirmation, got {other:?}"),
    }
}

#[gpui_kit::test]
fn a_download_batch_complete_fills_its_rows_totals(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "report.txt", 1024)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();
    let transfer_id = "download-batch-1";

    emit(&mut harness, download_start(&tab_id, transfer_id));
    emit(&mut harness, download_batch_complete(&tab_id));
    assert_eq!(
        harness.state(&tab_id, |state| {
            state
                .transfer(transfer_id)
                .map(|item| (item.transferred, item.total))
        }),
        Some(Some((1024, 1024)))
    );
    assert_eq!(
        harness.state(&tab_id, |state| {
            state.transfer(transfer_id).map(|item| item.status)
        }),
        Some(Some(SftpTransferStatus::Completed))
    );
}

fn paste_upload_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    }
}

#[gpui_kit::test]
fn the_upload_buttons_open_the_native_pickers(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    harness.open_drawer();

    assert!(harness.click(UPLOAD_FILES_ID));
    assert!(harness.visual.did_prompt_for_paths());
    harness.visual.simulate_path_prompt_response(|options| {
        assert!(options.files, "the files button picks files");
        assert!(!options.directories);
        assert!(options.multiple, "several files upload together");
        Some(vec![
            PathBuf::from("/local/one.txt"),
            PathBuf::from("/local/two.txt"),
        ])
    });
    harness.wait_until("the files upload", |harness| {
        !harness.ops.log.uploads().is_empty()
    });
    assert_eq!(
        harness.ops.log.uploads()[0].local_paths,
        ["/local/one.txt", "/local/two.txt"]
    );

    assert!(harness.click(UPLOAD_FOLDER_ID));
    assert!(harness.visual.did_prompt_for_paths());
    harness.visual.simulate_path_prompt_response(|options| {
        assert!(!options.files, "the folder button picks folders");
        assert!(options.directories);
        assert!(options.multiple);
        Some(vec![PathBuf::from("/local/photos")])
    });
    harness.wait_until("the folder upload", |harness| {
        harness.ops.log.uploads().len() > 1
    });
    assert_eq!(harness.ops.log.uploads()[1].local_paths, ["/local/photos"]);
}

fn pasted_path() -> String {
    if cfg!(windows) {
        r"C:\local\pasted.txt".to_string()
    } else {
        "/local/pasted.txt".to_string()
    }
}

#[gpui_kit::test]
fn only_enabled_file_pastes_start_uploads(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![]);
    let config = tterm_core::config::AppConfig {
        sftp_paste_upload_enabled: true,
        ..Default::default()
    };
    let mut harness = Harness::configured(cx, &mock, small_preview(), config);
    harness.open_drawer();
    harness
        .visual
        .update(|_, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(pasted_path())));
    harness.press(paste_upload_chord());
    assert!(harness.ops.log.upload_checks().is_empty());
    paste_files(&mut harness);
    harness.wait_until("one file upload", |h| !h.ops.log.uploads().is_empty());
    assert_eq!(harness.ops.log.uploads()[0].local_paths, [pasted_path()]);
    assert_eq!(harness.ops.log.upload_checks().len(), 1);
}

fn paste_files(harness: &mut Harness<'_>) {
    let paths = gpui_kit::ExternalPaths(vec![PathBuf::from(pasted_path())].into());
    harness.visual.update(|_, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardEntry::ExternalPaths(paths).into())
    });
    harness.press(paste_upload_chord());
}

#[gpui_kit::test]
fn default_settings_reject_clipboard_uploads(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![]);
    let mut harness = Harness::new(cx, &mock, small_preview());
    harness.open_drawer();
    paste_files(&mut harness);
    harness.render();
    assert!(harness.ops.log.upload_checks().is_empty());
    assert!(harness.ops.log.uploads().is_empty());
}

#[gpui_kit::test]
fn the_selection_bar_downloads_every_checked_row(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![file(START_DIR, "a.txt", 1), file(START_DIR, "b.txt", 2)],
    );
    let mut harness = Harness::new(cx, &mock, small_preview());
    let tab_id = harness.open_drawer();

    assert!(harness.click(SELECTION_MODE_ID));
    assert!(harness.click_row(&tab_id, "a.txt"));
    assert!(harness.click_row(&tab_id, "b.txt"));
    assert!(harness.click(DOWNLOAD_SELECTED_ID));
    assert!(harness.visual.did_prompt_for_paths());
    harness.visual.simulate_path_prompt_response(|options| {
        assert!(options.directories);
        assert!(!options.multiple);
        Some(vec![PathBuf::from("/local/selected")])
    });
    harness.wait_until("the selection download", |harness| {
        !harness.ops.log.download_batches().is_empty()
    });
    let batches = harness.ops.log.download_batches();
    assert_eq!(
        batches[0].remote_paths,
        ["/home/user/a.txt", "/home/user/b.txt"]
    );
    assert_eq!(batches[0].local_parent_path, "/local/selected");
}
