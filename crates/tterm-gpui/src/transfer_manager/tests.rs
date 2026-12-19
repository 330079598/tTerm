//! Transfer manager tests: the pure store first, then the trigger and panel
//! over a real GPUI window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, MouseButton, TestAppContext, VisualTestContext, px};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteBatchStartEvent, DeleteMethod, DeleteProgressEvent,
};
use tterm_core::events::sftp::download::{
    DownloadBatchCompleteEvent, DownloadItemCompleteEvent, DownloadItemStartEvent,
    DownloadProgressEvent,
};
use tterm_core::events::sftp::upload::{
    QueuedUploadRequest, UploadBatchCompleteEvent, UploadBatchStartEvent, UploadItemCompleteEvent,
    UploadItemProgressEvent, UploadItemStartEvent,
};
use tterm_core::events::zmodem::{
    TransferCompletePayload, TransferEvent, TransferProgressPayload, TransferStartPayload,
};
use tterm_core::i18n::language::Language;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::view::transfer::{TransferDirection, TransferKind, TransferStatus};
use tterm_ui::tokens::palette::DARK;

use super::TransferManagerHooks;
use super::TransferManagerView;
use super::item::{
    TRANSFER_ITEM_CANCEL_PREFIX, TRANSFER_ITEM_EXPAND_PREFIX, TRANSFER_ITEM_PREFIX,
    TRANSFER_ITEM_REMOVE_PREFIX, TRANSFER_ITEM_RETRY_PREFIX,
};
use super::panel::{
    TRANSFER_BACKDROP_ID, TRANSFER_CLEAR_COMPLETED_ID, TRANSFER_CLOSE_ID, TRANSFER_PANEL_ID,
};
use super::store::cancel::CancelTarget;
use super::store::{
    DownloadBatchRegistration, PanelRow, PanelSection, TransferRetry, TransferStore,
};
use super::trigger::{TRANSFER_TRIGGER_BADGE_ID, TRANSFER_TRIGGER_ID, TRANSFER_TRIGGER_RING_ID};
use crate::locale::Locale;

fn upload_start(tab_id: &str, transfer_id: &str, file_size: u64) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: tab_id.to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: None,
            file_name: format!("{transfer_id}.bin"),
            file_size,
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
            queued: false,
            queued_request: None,
        },
    }
}

fn upload_child_start(tab_id: &str, batch_id: &str, transfer_id: &str) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: tab_id.to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: Some(batch_id.to_owned()),
            file_name: format!("{transfer_id}.bin"),
            file_size: 100,
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
            queued: false,
            queued_request: None,
        },
    }
}

fn upload_progress(transfer_id: &str, transferred: u64, total: u64, progress: u32) -> SftpEvent {
    upload_progress_from(transfer_id, transferred, total, progress, 0)
}

fn upload_progress_from(
    transfer_id: &str,
    transferred: u64,
    total: u64,
    progress: u32,
    resumed_from: u64,
) -> SftpEvent {
    SftpEvent::UploadProgress {
        tab_id: "tab".to_owned(),
        payload: UploadItemProgressEvent {
            transfer_id: transfer_id.to_owned(),
            local_path: format!("/local/{transfer_id}.bin"),
            transferred,
            total,
            progress,
            resumed_from,
            parallelism: 2,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn upload_complete(
    transfer_id: &str,
    success: bool,
    cancelled: bool,
    error: Option<&str>,
    skipped: bool,
) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: "tab".to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: error.map(str::to_owned),
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
            cancelled,
            success,
            skipped,
        },
    }
}

fn upload_batch_start(batch_id: &str) -> SftpEvent {
    SftpEvent::UploadBatchStart {
        tab_id: "tab".to_owned(),
        payload: UploadBatchStartEvent {
            batch_id: batch_id.to_owned(),
            display_name: "photos".to_owned(),
            local_path: "/local/photos".to_owned(),
            local_paths: vec!["/local/photos".to_owned()],
            remote_base_path: "/remote".to_owned(),
            conflict_policy: ConflictPolicy::Rename,
        },
    }
}

fn upload_batch_complete(
    batch_id: &str,
    cancelled: bool,
    error: Option<&str>,
    failed: usize,
    succeeded: usize,
) -> SftpEvent {
    SftpEvent::UploadBatchComplete {
        tab_id: "tab".to_owned(),
        payload: UploadBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled,
            error: error.map(str::to_owned),
            failed,
            succeeded,
        },
    }
}

fn download_start(tab_id: &str, batch_id: &str, transfer_id: &str, size: u64) -> SftpEvent {
    SftpEvent::DownloadItemStart {
        tab_id: tab_id.to_owned(),
        payload: DownloadItemStartEvent {
            transfer_id: transfer_id.to_owned(),
            batch_id: batch_id.to_owned(),
            file_name: format!("{transfer_id}.bin"),
            file_size: size,
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
        },
    }
}

fn download_progress(
    transfer_id: &str,
    transferred: u64,
    total: u64,
    progress: u32,
    resumed_from: u64,
) -> SftpEvent {
    SftpEvent::DownloadProgress {
        tab_id: "tab".to_owned(),
        payload: DownloadProgressEvent {
            transfer_id: transfer_id.to_owned(),
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
            transferred,
            total,
            progress,
            resumed_from,
            parallelism: 1,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn download_complete(transfer_id: &str, success: bool, skipped: bool) -> SftpEvent {
    SftpEvent::DownloadItemComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadItemCompleteEvent {
            transfer_id: transfer_id.to_owned(),
            error: None,
            local_path: format!("/local/{transfer_id}.bin"),
            remote_path: format!("/remote/{transfer_id}.bin"),
            cancelled: false,
            success,
            skipped,
        },
    }
}

fn download_batch_complete(
    batch_id: &str,
    cancelled: bool,
    error: Option<&str>,
    transferred: u64,
    total: u64,
    skipped: u64,
    resumed: u64,
) -> SftpEvent {
    SftpEvent::DownloadBatchComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled,
            error: error.map(str::to_owned),
            transferred,
            total,
            skipped,
            resumed,
        },
    }
}

fn delete_start(batch_id: &str, total_entries: usize, truncated: bool) -> SftpEvent {
    SftpEvent::DeleteBatchStart {
        tab_id: "tab".to_owned(),
        payload: DeleteBatchStartEvent {
            batch_id: batch_id.to_owned(),
            entries: vec!["a".to_owned(), "b".to_owned()],
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries,
            total_files: total_entries.saturating_sub(1),
            total_truncated: truncated,
        },
    }
}

fn delete_progress(batch_id: &str, directories: usize, files: usize, path: &str) -> SftpEvent {
    SftpEvent::DeleteProgress {
        tab_id: "tab".to_owned(),
        payload: DeleteProgressEvent {
            batch_id: batch_id.to_owned(),
            current_path: path.to_owned(),
            deleted_directories: directories,
            deleted_files: files,
            failed: 0,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 10,
            total_files: 9,
            total_truncated: false,
        },
    }
}

fn delete_complete(
    batch_id: &str,
    directories: usize,
    files: usize,
    failed: usize,
    error: Option<&str>,
) -> SftpEvent {
    SftpEvent::DeleteBatchComplete {
        tab_id: "tab".to_owned(),
        payload: DeleteBatchCompleteEvent {
            batch_id: batch_id.to_owned(),
            cancelled: false,
            deleted_directories: directories,
            deleted_files: files,
            error: error.map(str::to_owned),
            failed,
            method: DeleteMethod::Sftp,
            total_directories: 1,
            total_entries: 10,
            total_files: 9,
            total_truncated: false,
        },
    }
}

fn batch_registration(id: &str) -> DownloadBatchRegistration {
    DownloadBatchRegistration {
        id: id.to_owned(),
        tab_id: "tab".to_owned(),
        display_name: "docs".to_owned(),
        remote_paths: vec!["/remote/a".to_owned(), "/remote/b".to_owned()],
        local_parent_path: "/local".to_owned(),
        conflict_policy: Some(ConflictPolicy::Skip),
    }
}

fn zmodem_start(
    transfer_id: &str,
    direction: &'static str,
    file_size: u64,
    size_unknown: bool,
) -> TransferEvent {
    TransferEvent::Start(TransferStartPayload {
        transfer_id: transfer_id.to_owned(),
        direction,
        file_name: format!("{transfer_id}.bin"),
        file_size,
        local_path: format!("/local/{transfer_id}.bin"),
        size_unknown,
    })
}

fn zmodem_progress(transfer_id: &str, transferred: u64, speed: u64) -> TransferEvent {
    TransferEvent::Progress(TransferProgressPayload {
        transfer_id: transfer_id.to_owned(),
        transferred,
        speed,
    })
}

fn zmodem_complete(
    transfer_id: &str,
    success: bool,
    cancelled: bool,
    error: Option<&str>,
) -> TransferEvent {
    TransferEvent::Complete(TransferCompletePayload {
        transfer_id: transfer_id.to_owned(),
        success,
        cancelled,
        error: error.map(str::to_owned),
    })
}

#[cfg(test)]
mod store_tests {
    use super::*;

    #[test]
    fn rapid_progress_is_throttled_until_fifty_ms_or_completion() {
        let mut store = TransferStore::new();
        assert!(store.apply_sftp_event_at(&upload_start("tab", "t1", 1000), 1000));
        store.apply_sftp_event_at(&upload_progress("t1", 100, 1000, 10), 1000);
        store.apply_sftp_event_at(&upload_progress("t1", 200, 1000, 20), 1020);
        assert_eq!(store.task("t1").map(|task| task.transferred), Some(100));
        store.apply_sftp_event_at(&upload_progress("t1", 300, 1000, 30), 1049);
        assert_eq!(store.task("t1").map(|task| task.transferred), Some(100));
        store.apply_sftp_event_at(&upload_progress("t1", 400, 1000, 40), 1050);
        assert_eq!(store.task("t1").map(|task| task.transferred), Some(400));
        // A final update always passes, even one millisecond after the last.
        store.apply_sftp_event_at(&upload_progress("t1", 1000, 1000, 100), 1051);
        assert_eq!(store.task("t1").map(|task| task.transferred), Some(1000));
    }

    #[test]
    fn speed_excludes_resumed_bytes_and_skipped_items() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_start("tab", "resumed", 1000), 1000);
        store.apply_sftp_event_at(&upload_progress_from("resumed", 600, 1000, 60, 500), 2000);
        let task = store.task("resumed").expect("the resumed row");
        assert!((task.speed - 100.0).abs() < 0.001, "speed {}", task.speed);
        store.apply_sftp_event_at(&upload_complete("resumed", true, false, None, false), 3000);
        let task = store.task("resumed").expect("the finished row");
        assert!((task.speed - 250.0).abs() < 0.001, "speed {}", task.speed);
        assert_eq!(task.transferred, 1000);
        assert!(!task.skipped);

        store.apply_sftp_event_at(&upload_start("tab", "skipped", 1000), 1000);
        store.apply_sftp_event_at(&upload_complete("skipped", true, false, None, true), 3000);
        let task = store.task("skipped").expect("the skipped row");
        assert!(task.skipped);
        assert_eq!(task.speed, 0.0);
        assert_eq!(task.transferred, 1000);
    }

    #[test]
    fn restarting_an_upload_batch_keeps_only_its_new_children() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_batch_start("retry"), 1000);
        store.apply_sftp_event_at(&upload_child_start("tab", "retry", "old-1"), 1100);
        store.apply_sftp_event_at(&upload_child_start("tab", "retry", "old-2"), 1200);
        store.apply_sftp_event_at(&upload_progress("old-1", 100, 100, 100), 1300);
        store.apply_sftp_event_at(&upload_complete("old-1", true, false, None, false), 1400);
        store.apply_sftp_event_at(&upload_progress("old-2", 100, 100, 100), 1500);
        store.apply_sftp_event_at(&upload_complete("old-2", true, false, None, false), 1600);
        let parent = store.task("retry").expect("the first batch");
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.transferred, 200);

        store.mark_paused("retry", 1700).expect("pause batch");
        store.apply_sftp_event_at(&upload_batch_complete("retry", true, None, 0, 2), 1800);
        assert!(store.resume_target("retry").is_some());
        store.prepare_resume("retry", 1900);

        store.apply_sftp_event_at(&upload_batch_start("retry"), 2000);
        let parent = store.task("retry").expect("the restarted batch");
        assert_eq!(parent.file_size, 0);
        assert_eq!(parent.transferred, 0);
        assert_eq!(parent.status, TransferStatus::Pending);
        assert!(parent.size_unknown);
        assert!(store.task("old-1").is_none());
        assert!(store.task("old-2").is_none());

        store.apply_sftp_event_at(&upload_child_start("tab", "retry", "new-1"), 2100);
        store.apply_sftp_event_at(&upload_child_start("tab", "retry", "new-2"), 2200);
        let parent = store.task("retry").expect("the restarted batch");
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.transferred, 0);
        assert_eq!(parent.status, TransferStatus::Transferring);

        store.apply_sftp_event_at(&upload_progress("new-1", 100, 100, 100), 2300);
        store.apply_sftp_event_at(&upload_complete("new-1", true, false, None, false), 2400);
        let parent = store.task("retry").expect("the restarted batch");
        assert_eq!(parent.transferred, 100);
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.status, TransferStatus::Transferring);

        store.apply_sftp_event_at(&upload_progress("new-2", 100, 100, 100), 2500);
        store.apply_sftp_event_at(&upload_complete("new-2", true, false, None, false), 2600);
        let parent = store.task("retry").expect("the restarted batch");
        assert_eq!(parent.transferred, 200);
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.status, TransferStatus::Pending);
    }

    #[test]
    fn upload_batch_aggregates_children_and_propagates_cancellation() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_batch_start("batch"), 1000);
        let parent = store.task("batch").expect("the batch");
        assert_eq!(parent.status, TransferStatus::Pending);
        assert!(parent.size_unknown);

        store.apply_sftp_event_at(&upload_child_start("tab", "batch", "c1"), 1100);
        store.apply_sftp_event_at(&upload_child_start("tab", "batch", "c2"), 1200);
        let parent = store.task("batch").expect("the batch");
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.status, TransferStatus::Transferring);
        assert!(!parent.size_unknown);

        store.apply_sftp_event_at(&upload_progress("c1", 100, 100, 100), 2200);
        let parent = store.task("batch").expect("the batch");
        assert_eq!(parent.transferred, 100);
        assert_eq!(parent.file_size, 200);
        assert_eq!(parent.status, TransferStatus::Transferring);

        store.apply_sftp_event_at(&upload_complete("c1", true, false, None, false), 2300);
        store.apply_sftp_event_at(&upload_progress("c2", 100, 100, 100), 2400);
        store.apply_sftp_event_at(&upload_complete("c2", true, false, None, false), 2500);
        let parent = store.task("batch").expect("the batch");
        assert_eq!(parent.transferred, 200);
        assert_eq!(parent.status, TransferStatus::Pending);

        store.apply_sftp_event_at(&upload_batch_complete("batch", false, None, 0, 2), 2600);
        let parent = store.task("batch").expect("the batch");
        assert_eq!(parent.status, TransferStatus::Completed);
        assert_eq!(parent.transferred, 200);
        assert!(parent.end_ms.is_some());

        // A cancelled batch marks its still-active children cancelled.
        store.apply_sftp_event_at(&upload_batch_start("cancel"), 3000);
        store.apply_sftp_event_at(&upload_child_start("tab", "cancel", "x1"), 3100);
        store.apply_sftp_event_at(&upload_child_start("tab", "cancel", "x2"), 3200);
        assert_eq!(
            store.mark_cancelled("cancel", 3300),
            Some(("cancel".to_owned(), CancelTarget::Sftp))
        );
        assert_eq!(
            store.task("cancel").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
        assert_eq!(
            store.task("x1").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
        assert_eq!(
            store.task("x2").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
        store.apply_sftp_event_at(&upload_batch_complete("cancel", true, None, 0, 0), 3400);
        assert_eq!(
            store.task("cancel").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
    }

    #[test]
    fn an_upload_batch_with_a_failed_child_fails_and_keeps_its_error() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_batch_start("partial"), 1000);
        store.apply_sftp_event_at(&upload_child_start("tab", "partial", "ok"), 1100);
        store.apply_sftp_event_at(&upload_child_start("tab", "partial", "bad"), 1200);
        store.apply_sftp_event_at(&upload_complete("ok", true, false, None, false), 1300);
        store.apply_sftp_event_at(
            &upload_complete("bad", false, false, Some("permission denied"), false),
            1400,
        );
        store.apply_sftp_event_at(&upload_batch_complete("partial", false, None, 1, 1), 1500);
        assert_eq!(
            store.task("partial").map(|task| task.status),
            Some(TransferStatus::Failed)
        );
        assert_eq!(
            store.task("bad").and_then(|task| task.error.as_deref()),
            Some("permission denied")
        );
        assert_eq!(
            store.task("ok").map(|task| task.status),
            Some(TransferStatus::Completed)
        );
    }

    #[test]
    fn download_batches_aggregate_and_exclude_skipped_and_resumed_bytes() {
        let mut store = TransferStore::new();
        store.register_download_batch(batch_registration("dbatch"), 1000);
        let parent = store.task("dbatch").expect("the batch");
        assert_eq!(parent.status, TransferStatus::Pending);
        assert!(parent.size_unknown);

        store.apply_sftp_event_at(&download_start("tab", "dbatch", "d1", 100), 1100);
        store.apply_sftp_event_at(&download_start("tab", "dbatch", "d2", 200), 1200);
        assert_eq!(store.task("dbatch").map(|task| task.file_size), Some(300));
        store.apply_sftp_event_at(&download_progress("d1", 50, 100, 50, 10), 1600);
        assert!((store.task("d1").map(|task| task.speed).unwrap_or(0.0) - 80.0).abs() < 0.001);
        store.apply_sftp_event_at(&download_complete("d1", true, true), 1700);
        assert_eq!(store.task("d1").map(|task| task.speed), Some(0.0));

        store.apply_sftp_event_at(
            &download_batch_complete("dbatch", false, None, 300, 300, 50, 20),
            3000,
        );
        let parent = store.task("dbatch").expect("the batch");
        assert_eq!(parent.status, TransferStatus::Completed);
        assert_eq!(parent.file_size, 300);
        assert_eq!(parent.transferred, 300);
        assert!(
            (parent.speed - 115.0).abs() < 0.001,
            "speed {}",
            parent.speed
        );
        assert!(parent.end_ms.is_some());
    }

    #[test]
    fn a_cancelled_download_batch_cancels_its_transferring_children() {
        let mut store = TransferStore::new();
        store.register_download_batch(batch_registration("cancel-d"), 1000);
        store.apply_sftp_event_at(&download_start("tab", "cancel-d", "a", 100), 1100);
        store.apply_sftp_event_at(&download_start("tab", "cancel-d", "b", 100), 1200);
        store.apply_sftp_event_at(
            &download_batch_complete("cancel-d", true, None, 0, 200, 0, 0),
            2000,
        );
        assert_eq!(
            store.task("cancel-d").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
        assert_eq!(
            store.task("a").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
        assert_eq!(
            store.task("b").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
    }

    #[test]
    fn delete_progress_counts_items_and_reports_the_current_path() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&delete_start("del", 10, false), 1000);
        let task = store.task("del").expect("the delete");
        assert_eq!(task.file_name, "a, b");
        assert_eq!(task.status, TransferStatus::Transferring);
        store.apply_sftp_event_at(&delete_progress("del", 2, 3, "/remote/a"), 2000);
        let task = store.task("del").expect("the delete");
        assert_eq!(task.transferred, 5);
        assert_eq!(task.remote_path, "/remote/a");
        assert!((task.speed - 5.0).abs() < 0.001, "speed {}", task.speed);
        store.apply_sftp_event_at(&delete_complete("del", 2, 3, 0, None), 3000);
        let task = store.task("del").expect("the delete");
        assert_eq!(task.status, TransferStatus::Completed);
        assert_eq!(task.transferred, 10);
        assert_eq!(task.end_ms, Some(3000));
        assert_eq!(task.speed, 0.0);

        store.apply_sftp_event_at(&delete_start("bad-del", 10, true), 4000);
        assert_eq!(
            store.task("bad-del").map(|task| task.size_unknown),
            Some(true)
        );
        store.apply_sftp_event_at(&delete_complete("bad-del", 1, 1, 2, None), 5000);
        let task = store.task("bad-del").expect("the failed delete");
        assert_eq!(task.status, TransferStatus::Failed);
        assert_eq!(task.transferred, 2);
    }

    #[test]
    fn remote_operations_cancel_through_the_remote_path() {
        let mut store = TransferStore::new();
        store.register_remote_operation(
            "zip",
            "tab",
            TransferDirection::Compress,
            "photos.tar.gz",
            "/remote/photos.tar.gz",
            1000,
        );
        let task = store.task("zip").expect("the compress");
        assert_eq!(task.cancel, CancelTarget::RemoteOperation);
        assert_eq!(task.status, TransferStatus::Transferring);
        assert_eq!(
            store.mark_cancelled("zip", 2000),
            Some(("zip".to_owned(), CancelTarget::RemoteOperation))
        );
        assert_eq!(
            store.task("zip").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );

        store.register_remote_operation(
            "unzip",
            "tab",
            TransferDirection::Extract,
            "photos.tar.gz",
            "/remote/photos",
            1000,
        );
        store.finish_remote_operation("unzip", Ok(false), 2000);
        assert_eq!(
            store.task("unzip").map(|task| task.status),
            Some(TransferStatus::Completed)
        );

        store.register_remote_operation(
            "cancelled-op",
            "tab",
            TransferDirection::Compress,
            "cancelled.tar.gz",
            "/remote/cancelled.tar.gz",
            1000,
        );
        store.finish_remote_operation("cancelled-op", Ok(true), 2000);
        assert_eq!(
            store.task("cancelled-op").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );

        store.register_remote_operation(
            "broken",
            "tab",
            TransferDirection::Extract,
            "broken.tar.gz",
            "/remote/broken",
            1000,
        );
        store.finish_remote_operation("broken", Err("bad archive".to_owned()), 2000);
        assert_eq!(
            store.task("broken").and_then(|task| task.error.as_deref()),
            Some("bad archive")
        );
    }

    #[test]
    fn manual_downloads_finish_from_success_cancellation_or_failure() {
        let mut store = TransferStore::new();
        store.register_download_file(
            "file",
            "tab",
            "fw.bin",
            "/remote/fw.bin",
            "/local/fw.bin",
            1000,
        );
        assert_eq!(
            store.task("file").map(|task| task.status),
            Some(TransferStatus::Pending)
        );
        store.apply_sftp_event_at(&download_progress("file", 500, 1000, 50, 0), 2000);
        assert_eq!(store.task("file").map(|task| task.file_size), Some(1000));
        store.finish_download("file", Ok(()), 3000);
        let task = store.task("file").expect("the file");
        assert_eq!(task.status, TransferStatus::Completed);
        assert_eq!(task.transferred, 1000);

        store.register_download_file(
            "cancelled",
            "tab",
            "a.bin",
            "/remote/a.bin",
            "/local/a.bin",
            1000,
        );
        store.finish_download("cancelled", Err("cancelled by user".to_owned()), 2000);
        assert_eq!(
            store.task("cancelled").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );

        store.register_download_file(
            "failed",
            "tab",
            "b.bin",
            "/remote/b.bin",
            "/local/b.bin",
            1000,
        );
        store.finish_download("failed", Err("disk full".to_owned()), 2000);
        assert_eq!(
            store.task("failed").and_then(|task| task.error.as_deref()),
            Some("disk full")
        );
    }

    #[test]
    fn retry_targets_only_failed_or_cancelled_rows_and_prepare_resets_them() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_start("tab", "retry", 1000), 1000);
        store.apply_sftp_event_at(
            &upload_complete("retry", false, false, Some("no"), false),
            2000,
        );
        let target = store.retry_target("retry").expect("a retry target");
        assert!(matches!(
            target,
            TransferRetry::UploadFile { ref local_path, .. }
                if local_path == "/local/retry.bin"
        ));
        assert!(store.retry_target("missing").is_none());
        store.prepare_retry("retry", 3000);
        let task = store.task("retry").expect("the reset row");
        assert_eq!(task.status, TransferStatus::Transferring);
        assert_eq!(task.start_ms, 3000);
        assert_eq!(task.speed, 0.0);
        assert!(task.end_ms.is_none());
        assert!(task.error.is_none());
        assert!(store.retry_target("retry").is_none());

        store.apply_sftp_event_at(&upload_complete("retry", true, false, None, false), 4000);
        assert!(store.retry_target("retry").is_none());
    }

    #[test]
    fn queued_upload_keeps_conflict_policy() {
        let mut store = TransferStore::new();
        let queued = SftpEvent::UploadItemStart {
            tab_id: "tab".to_owned(),
            payload: UploadItemStartEvent {
                transfer_id: "queued".to_owned(),
                batch_id: None,
                file_name: "report.txt".to_owned(),
                file_size: 100,
                local_path: "/local/report.txt".to_owned(),
                remote_path: "/remote/report.txt".to_owned(),
                queued: true,
                queued_request: Some(QueuedUploadRequest {
                    remote_base_path: "/remote".to_owned(),
                    conflict_policy: ConflictPolicy::Rename,
                    skip_existing: Some(false),
                }),
            },
        };
        store.apply_sftp_event_at(&queued, 1000);
        store
            .mark_paused("queued", 1500)
            .expect("pause queued upload");
        store.apply_sftp_event_at(&upload_complete("queued", false, true, None, false), 2000);
        match store.resume_target("queued") {
            Some(TransferRetry::UploadBatch {
                remote_base_path,
                conflict_policy,
                skip_existing,
                ..
            }) => {
                assert_eq!(remote_base_path, "/remote");
                assert_eq!(conflict_policy, ConflictPolicy::Rename);
                assert_eq!(skip_existing, Some(false));
            }
            other => panic!("the queued upload retries as a batch, got {other:?}"),
        }

        // A start with the resolved path retries the file itself.
        store.prepare_resume("queued", 2500);
        let resolved_start = SftpEvent::UploadItemStart {
            tab_id: "tab".to_owned(),
            payload: UploadItemStartEvent {
                transfer_id: "queued".to_owned(),
                batch_id: None,
                file_name: "report (1).txt".to_owned(),
                file_size: 100,
                local_path: "/local/report.txt".to_owned(),
                remote_path: "/remote/report (1).txt".to_owned(),
                queued: false,
                queued_request: None,
            },
        };
        store.apply_sftp_event_at(&resolved_start, 3000);
        let row = store.task("queued").expect("the resolved row");
        assert_eq!(row.file_name, "report (1).txt");
        store.apply_sftp_event_at(
            &upload_complete("queued", false, false, Some("no"), false),
            4000,
        );
        match store.retry_target("queued") {
            Some(TransferRetry::UploadFile {
                local_path,
                remote_path,
                ..
            }) => {
                assert_eq!(local_path, "/local/report.txt");
                assert_eq!(remote_path, "/remote/report (1).txt");
            }
            other => panic!("the resolved upload retries as a file, got {other:?}"),
        }
    }

    #[test]
    fn clear_keeps_active_batches_whole_and_remove_drops_children() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_batch_start("live"), 1000);
        store.apply_sftp_event_at(&upload_child_start("tab", "live", "done"), 1100);
        store.apply_sftp_event_at(&upload_child_start("tab", "live", "running"), 1200);
        store.apply_sftp_event_at(&upload_complete("done", true, false, None, false), 1300);
        store.apply_sftp_event_at(&upload_start("tab", "finished", 10), 1400);
        store.apply_sftp_event_at(&upload_complete("finished", true, false, None, false), 1500);
        store.toggle_batch_expanded("live");
        let rows = store.flattened_rows();
        assert!(matches!(
            rows.first(),
            Some(PanelRow::Section {
                section: PanelSection::Active,
                count: 1
            })
        ));
        assert!(rows.iter().any(|row| matches!(
            row,
            PanelRow::Task { id, nested: true } if id == "done"
        )));
        assert!(store.clear_completed());
        assert!(store.task("live").is_some());
        assert!(store.task("done").is_some());
        assert!(store.task("running").is_some());
        assert!(store.task("finished").is_none());
        assert!(store.remove("live"));
        assert!(store.task("live").is_none());
        assert!(store.task("done").is_none());
        assert!(store.task("running").is_none());
        assert!(!store.remove("live"));
    }

    #[test]
    fn the_summary_counts_active_top_level_rows_and_their_bytes() {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_start("tab", "u", 1000), 1000);
        store.apply_sftp_event_at(&upload_progress("u", 500, 1000, 50), 1100);
        store.register_download_file("d", "tab", "d.bin", "/remote/d.bin", "/local/d.bin", 1200);
        let summary = store.summary();
        assert_eq!(summary.kind, TransferKind::Mixed);
        assert_eq!(summary.active_count, 2);
        assert_eq!(summary.failed_count, 0);
        assert_eq!(summary.progress, Some(0.5));
    }

    #[test]
    fn one_hundred_transfers_stay_fast_and_summarize_correctly() {
        let mut store = TransferStore::new();
        let started = Instant::now();
        for index in 0..100 {
            let id = format!("t{index}");
            store.apply_sftp_event_at(&upload_start("tab", &id, 100), 1000 + index as u64);
        }
        for index in 0..100 {
            let id = format!("t{index}");
            store.apply_sftp_event_at(&upload_progress(&id, 50, 100, 50), 2000 + index as u64);
        }
        let summary = store.summary();
        assert_eq!(summary.active_count, 100);
        assert_eq!(summary.progress, Some(0.5));
        for index in 0..100 {
            let id = format!("t{index}");
            store.apply_sftp_event_at(&upload_complete(&id, true, false, None, false), 3000);
        }
        assert!(!store.has_active());
        assert!(store.has_completed());
        assert_eq!(store.visible_top_level().len(), 100);
        assert!(
            started.elapsed().as_secs() < 2,
            "100 transfers took too long"
        );
    }

    #[test]
    fn a_zmodem_transfer_starts_progresses_and_completes() {
        let mut store = TransferStore::new();
        store.apply_zmodem_event_at("gpui-0", &zmodem_start("z1", "upload", 1000, false), 1000);
        let task = store.task("z1").expect("the ZMODEM upload");
        assert_eq!(task.tab_id, "gpui-0");
        assert_eq!(task.direction, TransferDirection::Upload);
        assert_eq!(task.file_name, "z1.bin");
        assert_eq!(task.remote_path, "z1.bin", "the peer reports no path");
        assert_eq!(task.local_path, "/local/z1.bin");
        assert_eq!(task.file_size, 1000);
        assert_eq!(task.status, TransferStatus::Transferring);
        assert!(!task.size_unknown);
        assert!(task.retry.is_none(), "the peer's invite is gone");
        assert_eq!(
            task.cancel,
            CancelTarget::Zmodem {
                tab_id: "gpui-0".to_owned()
            }
        );

        store.apply_zmodem_event_at("gpui-0", &zmodem_progress("z1", 400, 2000), 1100);
        let task = store.task("z1").expect("the running upload");
        assert_eq!(task.transferred, 400);
        assert_eq!(task.speed, 2000.0, "the protocol measured the speed");
        assert_eq!(task.status, TransferStatus::Transferring);

        store.apply_zmodem_event_at("gpui-0", &zmodem_complete("z1", true, false, None), 1200);
        let task = store.task("z1").expect("the finished upload");
        assert_eq!(task.status, TransferStatus::Completed);
        assert_eq!(task.transferred, 1000, "the last bytes fill the bar");
        assert_eq!(task.speed, 0.0);
        assert_eq!(task.end_ms, Some(1200));

        store.apply_zmodem_event_at("gpui-0", &zmodem_start("z2", "download", 10, false), 1300);
        assert_eq!(
            store.task("z2").map(|task| task.direction),
            Some(TransferDirection::Download)
        );
    }

    #[test]
    fn zmodem_progress_is_throttled_like_a_sftp_sample() {
        let mut store = TransferStore::new();
        store.apply_zmodem_event_at("tab", &zmodem_start("z", "download", 1000, false), 1000);
        store.apply_zmodem_event_at("tab", &zmodem_progress("z", 100, 10), 1000);
        store.apply_zmodem_event_at("tab", &zmodem_progress("z", 200, 20), 1020);
        assert_eq!(store.task("z").map(|task| task.transferred), Some(100));
        store.apply_zmodem_event_at("tab", &zmodem_progress("z", 300, 30), 1049);
        assert_eq!(store.task("z").map(|task| task.transferred), Some(100));
        store.apply_zmodem_event_at("tab", &zmodem_progress("z", 400, 40), 1050);
        assert_eq!(store.task("z").map(|task| task.transferred), Some(400));
        // The last bytes always pass, even one millisecond after the last
        // sample, so a throttled transfer still reaches its end.
        store.apply_zmodem_event_at("tab", &zmodem_progress("z", 1000, 50), 1051);
        assert_eq!(store.task("z").map(|task| task.transferred), Some(1000));
    }

    #[test]
    fn a_zmodem_sender_without_a_size_keeps_the_bytes_it_received() {
        let mut store = TransferStore::new();
        store.apply_zmodem_event_at("tab", &zmodem_start("x", "download", 0, true), 1000);
        let task = store.task("x").expect("the XMODEM receive");
        assert!(task.size_unknown);
        assert_eq!(task.file_size, 0);

        store.apply_zmodem_event_at("tab", &zmodem_progress("x", 700, 5), 1100);
        store.apply_zmodem_event_at("tab", &zmodem_complete("x", true, false, None), 1200);
        let task = store.task("x").expect("the finished receive");
        assert_eq!(task.status, TransferStatus::Completed);
        assert!(task.size_unknown, "no total was ever reported");
        assert_eq!(task.file_size, 0);
        assert_eq!(task.transferred, 700, "the arrived bytes stay visible");
    }

    #[test]
    fn a_zmodem_completion_reports_cancellation_and_failure() {
        let mut store = TransferStore::new();
        store.apply_zmodem_event_at("tab", &zmodem_start("c", "upload", 100, false), 1000);
        store.apply_zmodem_event_at("tab", &zmodem_complete("c", false, true, None), 1100);
        let cancelled = store.task("c").expect("the cancelled upload");
        assert_eq!(cancelled.status, TransferStatus::Cancelled);
        assert!(cancelled.error.is_none());
        assert_eq!(cancelled.end_ms, Some(1100));

        store.apply_zmodem_event_at("tab", &zmodem_start("f", "download", 100, false), 1000);
        store.apply_zmodem_event_at(
            "tab",
            &zmodem_complete("f", false, false, Some("the link was lost")),
            1200,
        );
        let failed = store.task("f").expect("the failed download");
        assert_eq!(failed.status, TransferStatus::Failed);
        assert_eq!(failed.error.as_deref(), Some("the link was lost"));
        assert_eq!(failed.speed, 0.0);
        assert!(store.task("f").is_some_and(|task| task.retry.is_none()));
    }

    #[test]
    fn cancelling_a_zmodem_row_names_its_session() {
        let mut store = TransferStore::new();
        store.apply_zmodem_event("gpui-3", &zmodem_start("z", "upload", 10, false));
        assert_eq!(
            store.mark_cancelled("z", 2000),
            Some((
                "z".to_owned(),
                CancelTarget::Zmodem {
                    tab_id: "gpui-3".to_owned()
                }
            ))
        );
        assert_eq!(
            store.task("z").map(|task| task.status),
            Some(TransferStatus::Cancelled)
        );
    }
}

/// The hooks a window test records calls through.
struct HookLog {
    cancels: Rc<RefCell<Vec<(String, CancelTarget)>>>,
    retries: Rc<RefCell<Vec<(String, TransferRetry)>>>,
    closes: Rc<Cell<usize>>,
}

impl HookLog {
    fn new() -> (Self, TransferManagerHooks) {
        let cancels = Rc::new(RefCell::new(Vec::new()));
        let retries = Rc::new(RefCell::new(Vec::new()));
        let closes = Rc::new(Cell::new(0));
        let hooks = TransferManagerHooks {
            on_cancel: {
                let cancels = Rc::clone(&cancels);
                Rc::new(move |id: String, target: CancelTarget, _cx: &mut App| {
                    cancels.borrow_mut().push((id, target));
                })
            },
            on_retry: {
                let retries = Rc::clone(&retries);
                Rc::new(move |id: String, target: TransferRetry, _cx: &mut App| {
                    retries.borrow_mut().push((id, target));
                })
            },
            on_prioritize: None,
            on_direction_preference: None,
            on_discard_checkpoint: None,
            on_close: {
                let closes = Rc::clone(&closes);
                Some(Rc::new(move |_window, _cx: &mut App| {
                    closes.set(closes.get() + 1);
                }))
            },
        };
        (
            Self {
                cancels,
                retries,
                closes,
            },
            hooks,
        )
    }
}

struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    manager: Entity<TransferManagerView>,
    visual: &'a mut VisualTestContext,
    log: HookLog,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let (log, hooks) = HookLog::new();
        cx.update(gpui_kit::init);
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let manager = cx.new(|cx| TransferManagerView::new(locale, DARK, hooks, cx));
            built = Some(manager.clone());
            gpui_kit::base::Root::new(manager, window, cx)
        });
        Self {
            _root: root,
            manager: built.expect("the transfer manager is built with the window"),
            visual,
            log,
        }
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    fn click_backdrop(&mut self) -> bool {
        let Some(bounds) = self.bounds(TRANSFER_BACKDROP_ID) else {
            return false;
        };
        let target = gpui_kit::point(
            bounds.origin.x + px(8.0),
            bounds.origin.y + bounds.size.height - px(8.0),
        );
        self.visual
            .simulate_mouse_down(target, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(target, MouseButton::Left, Default::default());
        self.render();
        true
    }

    fn emit(&mut self, event: SftpEvent) {
        let manager = self.manager.clone();
        self.visual.update(|_, cx| {
            manager.update(cx, |view, cx| {
                view.handle_sftp_event(&event, cx);
            });
        });
        self.render();
    }

    fn emit_zmodem(&mut self, tab_id: &str, event: TransferEvent) {
        let manager = self.manager.clone();
        self.visual.update(|_, cx| {
            manager.update(cx, |view, cx| {
                view.handle_zmodem_event(tab_id, &event, cx);
            });
        });
        self.render();
    }

    fn read<R>(&mut self, f: impl FnOnce(&TransferManagerView) -> R) -> R {
        self.manager.read_with(self.visual, |view, _| f(view))
    }

    fn is_open(&mut self) -> bool {
        self.read(TransferManagerView::is_open)
    }

    fn open(&mut self) {
        assert!(self.click(TRANSFER_TRIGGER_ID), "the trigger is shown");
        assert!(self.is_open(), "the panel opens");
    }
}

#[test]
fn the_panel_position_follows_the_trigger_and_clamps_to_the_window_margin() {
    let trigger = |x: f32, y: f32| gpui_kit::Bounds {
        origin: gpui_kit::point(px(x), px(y)),
        size: gpui_kit::size(px(80.0), px(32.0)),
    };
    assert_eq!(
        super::panel::panel_origin(trigger(200.0, 2.0), 1920.0, 420.0),
        (200.0, 42.0)
    );
    assert_eq!(
        super::panel::panel_origin(trigger(4.0, 2.0), 1920.0, 420.0),
        (12.0, 42.0)
    );
    assert_eq!(
        super::panel::panel_origin(trigger(1600.0, 2.0), 1920.0, 420.0),
        (1488.0, 42.0)
    );
    assert_eq!(
        super::panel::panel_origin(trigger(0.0, 2.0), 300.0, 280.0),
        (12.0, 42.0)
    );
}

#[gpui_kit::test]
fn the_panel_opens_directly_below_the_trigger(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_start("tab", "a", 1000));
    let trigger = harness
        .bounds(TRANSFER_TRIGGER_ID)
        .expect("the trigger is laid out");
    harness.open();
    let panel = harness
        .bounds(TRANSFER_PANEL_ID)
        .expect("the panel is open");
    assert!(
        (f32::from(panel.top()) - (f32::from(trigger.bottom()) + 8.0)).abs() < 0.5,
        "the panel starts 8 px below the trigger: {panel:?} under {trigger:?}"
    );
    assert!(
        (f32::from(panel.left()) - 12.0).abs() < 0.5,
        "the panel stays inside the left window margin: {panel:?}"
    );
    assert!(
        (f32::from(panel.size.width) - 420.0).abs() < 0.5,
        "the panel keeps its 420 px width: {panel:?}"
    );
}

#[gpui_kit::test]
fn the_trigger_appears_with_active_count_progress_and_failures(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.render();
    assert!(!harness.shown(TRANSFER_TRIGGER_ID));

    harness.emit(upload_start("tab", "a", 1000));
    assert!(harness.shown(TRANSFER_TRIGGER_ID));
    assert_eq!(harness.read(|view| view.store.summary().active_count), 1);
    assert!(
        harness.shown(TRANSFER_TRIGGER_RING_ID),
        "an unknown total still draws the ring"
    );
    harness.emit(upload_progress("a", 500, 1000, 50));
    assert_eq!(
        harness.read(|view| view.store.summary().progress),
        Some(0.5)
    );
    assert!(
        harness.shown(TRANSFER_TRIGGER_RING_ID),
        "a known total keeps the same ring"
    );
    assert!(harness.shown(TRANSFER_TRIGGER_BADGE_ID));

    harness.emit(upload_complete("a", true, false, None, false));
    assert_eq!(harness.read(|view| view.store.summary().active_count), 0);
    assert!(harness.shown(TRANSFER_TRIGGER_ID));
    assert!(
        !harness.shown(TRANSFER_TRIGGER_RING_ID),
        "an idle trigger shows no ring"
    );

    harness.emit(upload_start("tab", "b", 10));
    assert!(harness.shown(TRANSFER_TRIGGER_RING_ID));
    harness.emit(upload_complete("b", false, false, Some("no"), false));
    assert_eq!(harness.read(|view| view.store.summary().failed_count), 1);
    assert!(harness.shown(TRANSFER_TRIGGER_ID));
    assert!(
        !harness.shown(TRANSFER_TRIGGER_RING_ID),
        "a failed trigger shows no ring"
    );
}

#[gpui_kit::test]
fn close_and_outside_click_hide_the_panel_and_call_the_close_hook(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_start("tab", "a", 1000));
    harness.open();
    assert!(harness.shown(TRANSFER_PANEL_ID));

    assert!(harness.click(TRANSFER_CLOSE_ID));
    assert!(!harness.is_open());
    assert!(!harness.shown(TRANSFER_PANEL_ID));
    assert_eq!(harness.log.closes.get(), 1);

    harness.open();
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert!(harness.click_backdrop());
    assert!(!harness.is_open());
    assert_eq!(harness.log.closes.get(), 2);
}

#[gpui_kit::test]
fn clear_completed_removes_finished_rows_and_keeps_active_ones(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_start("tab", "active", 1000));
    harness.emit(upload_start("tab", "finished", 10));
    harness.emit(upload_complete("finished", true, false, None, false));
    harness.open();
    assert!(harness.shown(TRANSFER_CLEAR_COMPLETED_ID));
    assert!(harness.click(TRANSFER_CLEAR_COMPLETED_ID));
    assert!(harness.read(|view| view.store.task("active").is_some()));
    assert!(harness.read(|view| view.store.task("finished").is_none()));
    assert!(harness.shown(TRANSFER_PANEL_ID));
}

#[gpui_kit::test]
fn cancel_and_retry_buttons_forward_the_window_hooks(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_start("tab", "cancel-me", 1000));
    harness.open();
    assert!(harness.click(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}cancel-me")));
    assert_eq!(
        harness.log.cancels.borrow().as_slice(),
        [("cancel-me".to_owned(), CancelTarget::Sftp)]
    );
    assert_eq!(
        harness.read(|view| view.store.task("cancel-me").map(|task| task.status)),
        Some(TransferStatus::Cancelled)
    );

    harness.emit(upload_start("tab", "retry-me", 1000));
    harness.emit(upload_complete(
        "retry-me",
        false,
        false,
        Some("temporary"),
        false,
    ));
    assert!(harness.shown(&format!("{TRANSFER_ITEM_RETRY_PREFIX}retry-me")));
    assert!(harness.click(&format!("{TRANSFER_ITEM_RETRY_PREFIX}retry-me")));
    let retries = harness.log.retries.borrow();
    assert_eq!(retries.len(), 1);
    assert!(matches!(
        retries[0],
        (ref id, TransferRetry::UploadFile { .. }) if id == "retry-me"
    ));
    drop(retries);
    assert_eq!(
        harness.read(|view| view.store.task("retry-me").map(|task| task.status)),
        Some(TransferStatus::Transferring)
    );
    assert!(harness.shown(&format!("{TRANSFER_ITEM_CANCEL_PREFIX}retry-me")));

    harness.emit(upload_start("tab", "remove-me", 1000));
    harness.emit(upload_complete(
        "remove-me",
        false,
        false,
        Some("no"),
        false,
    ));
    assert!(harness.shown(&format!("{TRANSFER_ITEM_REMOVE_PREFIX}remove-me")));
    assert!(harness.click(&format!("{TRANSFER_ITEM_REMOVE_PREFIX}remove-me")));
    assert!(harness.read(|view| view.store.task("remove-me").is_none()));
}

#[gpui_kit::test]
fn expanding_a_folder_batch_shows_its_nested_cards(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_batch_start("batch"));
    harness.emit(upload_child_start("tab", "batch", "c1"));
    harness.emit(upload_child_start("tab", "batch", "c2"));
    harness.open();
    assert!(harness.shown(&format!("{TRANSFER_ITEM_PREFIX}batch")));
    assert!(!harness.shown(&format!("{TRANSFER_ITEM_PREFIX}c1")));

    let expand = format!("{TRANSFER_ITEM_EXPAND_PREFIX}batch");
    assert!(harness.click(&expand));
    assert!(harness.shown(&format!("{TRANSFER_ITEM_PREFIX}c1")));
    assert!(harness.shown(&format!("{TRANSFER_ITEM_PREFIX}c2")));

    assert!(harness.click(&expand));
    assert!(!harness.shown(&format!("{TRANSFER_ITEM_PREFIX}c1")));
}

#[gpui_kit::test]
fn one_hundred_active_transfers_render_inside_the_open_panel(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    for index in 0..100 {
        harness.emit(upload_start("tab", &format!("stress-{index}"), 1000));
    }
    harness.open();
    let started = Instant::now();
    harness.render();
    assert!(harness.shown(TRANSFER_PANEL_ID));
    assert_eq!(harness.read(|view| view.store.summary().active_count), 100);
    assert!(
        started.elapsed().as_secs() < 5,
        "100 transfer cards took too long to render"
    );
}

#[gpui_kit::test]
fn zmodem_events_draw_rows_and_cancel_through_the_zmodem_hook(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit_zmodem("gpui-0", zmodem_start("z1", "upload", 1000, false));
    assert!(harness.shown(TRANSFER_TRIGGER_ID));
    harness.open();
    assert!(harness.shown(&format!("{TRANSFER_ITEM_PREFIX}z1")));

    harness.emit_zmodem("gpui-0", zmodem_progress("z1", 500, 4096));
    assert_eq!(
        harness.read(|view| view.store.summary().progress),
        Some(0.5)
    );
    harness.emit_zmodem("gpui-0", zmodem_complete("z1", true, false, None));
    assert_eq!(
        harness.read(|view| view.store.task("z1").map(|task| task.status)),
        Some(TransferStatus::Completed)
    );
    assert!(
        !harness.shown(&format!("{TRANSFER_ITEM_RETRY_PREFIX}z1")),
        "a ZMODEM transfer has no peer left to retry"
    );

    // A failed transfer keeps its remove button and its error, but still
    // offers no retry.
    harness.emit_zmodem("gpui-0", zmodem_start("f", "download", 10, false));
    harness.emit_zmodem(
        "gpui-0",
        zmodem_complete("f", false, false, Some("the link was lost")),
    );
    assert_eq!(
        harness.read(|view| view.store.task("f").and_then(|task| task.error.clone())),
        Some("the link was lost".to_owned())
    );
    assert!(!harness.shown(&format!("{TRANSFER_ITEM_RETRY_PREFIX}f")));

    // Cancelling a running row reports the ZMODEM target, not an SFTP one.
    harness.emit_zmodem("gpui-0", zmodem_start("z2", "upload", 10, false));
    let cancel = format!("{TRANSFER_ITEM_CANCEL_PREFIX}z2");
    assert!(harness.shown(&cancel));
    assert!(harness.click(&cancel));
    assert_eq!(
        harness.log.cancels.borrow().as_slice(),
        [(
            "z2".to_owned(),
            CancelTarget::Zmodem {
                tab_id: "gpui-0".to_owned()
            }
        )]
    );
    assert_eq!(
        harness.read(|view| view.store.task("z2").map(|task| task.status)),
        Some(TransferStatus::Cancelled)
    );
}

#[gpui_kit::test]
fn an_all_failed_upload_batch_reports_the_localized_count(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_batch_start("all-failed"));
    harness.emit(upload_child_start("tab", "all-failed", "first"));
    harness.emit(upload_child_start("tab", "all-failed", "second"));
    harness.emit(upload_complete(
        "first",
        false,
        false,
        Some("permission denied"),
        false,
    ));
    harness.emit(upload_complete(
        "second",
        false,
        false,
        Some("disk full"),
        false,
    ));
    harness.emit(upload_batch_complete("all-failed", false, None, 2, 0));

    let batch = harness
        .read(|view| view.store.task("all-failed").cloned())
        .expect("the failed batch");
    assert_eq!(batch.status, TransferStatus::Failed);
    assert_eq!(batch.error.as_deref(), Some("2 upload(s) failed"));
}

#[gpui_kit::test]
fn a_partially_failed_upload_batch_reports_the_localized_counts(cx: &mut TestAppContext) {
    let mut harness = Harness::new(cx);
    harness.emit(upload_batch_start("partial"));
    harness.emit(upload_child_start("tab", "partial", "landed"));
    harness.emit(upload_child_start("tab", "partial", "lost"));
    harness.emit(upload_complete("landed", true, false, None, false));
    harness.emit(upload_complete(
        "lost",
        false,
        false,
        Some("permission denied"),
        false,
    ));
    harness.emit(upload_batch_complete("partial", false, None, 1, 1));

    let batch = harness
        .read(|view| view.store.task("partial").cloned())
        .expect("the partially failed batch");
    assert_eq!(batch.status, TransferStatus::Failed);
    assert_eq!(
        batch.error.as_deref(),
        Some("1 upload(s) succeeded, 1 failed")
    );
}
