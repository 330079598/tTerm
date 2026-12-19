//! Lifecycle ordering tests for transfer pause, cancel and completion paths.

use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::download::{DownloadBatchCompleteEvent, DownloadItemCompleteEvent};
use tterm_core::events::sftp::upload::{
    UploadItemCompleteEvent, UploadItemProgressEvent, UploadItemStartEvent,
};
use tterm_core::sftp::view::transfer::TransferStatus;

use super::super::cancel::CancelTarget;
use super::super::{DownloadBatchRegistration, TransferRetry, TransferStore};

fn upload_start(id: &str, size: u64) -> SftpEvent {
    SftpEvent::UploadItemStart {
        tab_id: "tab".to_owned(),
        payload: UploadItemStartEvent {
            transfer_id: id.to_owned(),
            batch_id: None,
            file_name: format!("{id}.bin"),
            file_size: size,
            local_path: format!("/local/{id}.bin"),
            remote_path: format!("/remote/{id}.bin"),
            queued: false,
            queued_request: None,
        },
    }
}

fn upload_progress(id: &str, transferred: u64, total: u64, progress: u32) -> SftpEvent {
    SftpEvent::UploadProgress {
        tab_id: "tab".to_owned(),
        payload: UploadItemProgressEvent {
            transfer_id: id.to_owned(),
            local_path: format!("/local/{id}.bin"),
            transferred,
            total,
            progress,
            resumed_from: 0,
            parallelism: 1,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn upload_complete(id: &str, success: bool, cancelled: bool) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: "tab".to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: id.to_owned(),
            error: None,
            local_path: format!("/local/{id}.bin"),
            remote_path: format!("/remote/{id}.bin"),
            cancelled,
            success,
            skipped: false,
        },
    }
}

fn download_complete(id: &str, success: bool, skipped: bool) -> SftpEvent {
    SftpEvent::DownloadItemComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadItemCompleteEvent {
            transfer_id: id.to_owned(),
            error: None,
            local_path: format!("/local/{id}.bin"),
            remote_path: format!("/remote/{id}.bin"),
            cancelled: false,
            success,
            skipped,
        },
    }
}

fn download_batch_complete(id: &str) -> SftpEvent {
    SftpEvent::DownloadBatchComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadBatchCompleteEvent {
            batch_id: id.to_owned(),
            cancelled: false,
            error: None,
            transferred: 0,
            total: 0,
            skipped: 0,
            resumed: 0,
        },
    }
}

fn cancelled_download_batch_complete(id: &str) -> SftpEvent {
    SftpEvent::DownloadBatchComplete {
        tab_id: "tab".to_owned(),
        payload: DownloadBatchCompleteEvent {
            batch_id: id.to_owned(),
            cancelled: true,
            error: None,
            transferred: 0,
            total: 0,
            skipped: 0,
            resumed: 0,
        },
    }
}

#[test]
fn download_batch_stop_waits_for_both_notices_before_resume() {
    for pause in [false, true] {
        for batch_first in [false, true] {
            let mut store = TransferStore::new();
            assert!(store.register_download_batch(
                DownloadBatchRegistration {
                    id: "b".to_owned(),
                    tab_id: "tab".to_owned(),
                    display_name: "folder".to_owned(),
                    remote_paths: vec!["/remote/folder".to_owned()],
                    local_parent_path: "/local".to_owned(),
                    conflict_policy: None,
                },
                1000,
            ));
            let expected = if pause {
                assert!(store.mark_paused("b", 1100).is_some());
                TransferStatus::Pending
            } else {
                assert!(store.mark_cancelled("b", 1100).is_some());
                TransferStatus::Transferring
            };
            store.queue_resume("b");
            if batch_first {
                store.apply_sftp_event_at(&cancelled_download_batch_complete("b"), 1200);
                assert!(store.take_ready_resume_targets(1300).is_empty());
                store.finish_download("b", Err("Download cancelled by user".to_owned()), 1400);
            } else {
                store.finish_download("b", Err("Download cancelled by user".to_owned()), 1200);
                assert!(store.take_ready_resume_targets(1300).is_empty());
                store.apply_sftp_event_at(&cancelled_download_batch_complete("b"), 1400);
            }
            assert!(!store.is_stopping("b"));
            let resumptions = store.take_ready_resume_targets(1500);
            assert_eq!(resumptions.len(), 1);
            assert!(matches!(
                resumptions[0],
                (ref id, TransferRetry::DownloadBatch { .. }) if id == "b"
            ));
            assert_eq!(store.task("b").map(|task| task.status), Some(expected));
        }
    }
}

#[test]
fn download_batch_failure_before_batch_event_still_finishes() {
    let mut store = TransferStore::new();
    assert!(store.register_download_batch(
        DownloadBatchRegistration {
            id: "b".to_owned(),
            tab_id: "tab".to_owned(),
            display_name: "folder".to_owned(),
            remote_paths: vec!["/remote/folder".to_owned()],
            local_parent_path: "/local".to_owned(),
            conflict_policy: None,
        },
        1000,
    ));
    store.finish_download("b", Err("permission denied".to_owned()), 1200);
    let task = store.task("b").expect("the finished download batch");
    assert_eq!(task.status, TransferStatus::Failed);
    assert_eq!(task.end_ms, Some(1200));
}

#[test]
fn pause_then_quick_resume_waits_for_the_stop_acknowledgement() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("slow", 1000), 1000);
    assert_eq!(
        store.mark_paused("slow", 1100),
        Some(("slow".to_owned(), CancelTarget::Sftp))
    );
    assert_eq!(
        store.task("slow").map(|task| task.status),
        Some(TransferStatus::Paused)
    );
    assert!(store.is_stopping("slow"));
    assert!(store.resume_target("slow").is_none());
    store.queue_resume("slow");
    assert!(store.take_ready_resume_targets(1200).is_empty());

    store.apply_sftp_event_at(&upload_progress("slow", 500, 1000, 50), 1300);
    let paused = store.task("slow").expect("the paused transfer");
    assert_eq!(paused.status, TransferStatus::Paused);
    assert_eq!(paused.transferred, 0);

    store.apply_sftp_event_at(&upload_complete("slow", false, true), 1400);
    assert!(!store.is_stopping("slow"));
    assert_eq!(
        store.task("slow").map(|task| task.status),
        Some(TransferStatus::Paused)
    );
    let resumptions = store.take_ready_resume_targets(1500);
    assert_eq!(resumptions.len(), 1);
    assert!(matches!(
        resumptions[0],
        (ref id, TransferRetry::UploadFile { .. }) if id == "slow"
    ));
    assert_eq!(
        store.task("slow").map(|task| task.status),
        Some(TransferStatus::Pending)
    );
}

#[test]
fn cancelled_sftp_transfer_stays_until_stop_and_then_clear_removes_it() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("held", 1000), 1000);
    assert!(store.mark_cancelled("held", 1100).is_some());
    assert!(!store.remove("held"));
    assert!(!store.clear_completed());
    assert_eq!(
        store.task("held").map(|task| task.status),
        Some(TransferStatus::Cancelled)
    );
    assert!(store.take_pending_discards().is_empty());

    store.apply_sftp_event_at(&upload_complete("held", false, true), 1200);
    assert_eq!(store.take_pending_discards().len(), 1);
    assert!(!store.is_stopping("held"));
    assert!(store.remove("held"));
    assert!(store.task("held").is_none());
}

#[test]
fn cancel_while_pausing_waits_for_the_stop_ack_before_discarding() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("u", 1000), 1000);
    assert!(store.mark_paused("u", 1100).is_some());
    store.queue_resume("u");
    assert_eq!(store.mark_cancelled("u", 1200), None);
    assert_eq!(
        store.task("u").map(|task| task.status),
        Some(TransferStatus::Cancelled)
    );
    assert!(store.take_pending_discards().is_empty());
    assert!(store.is_stopping("u"));

    store.apply_sftp_event_at(&upload_complete("u", false, true), 1300);
    let discards = store.take_pending_discards();
    assert_eq!(discards.len(), 1);
    assert_eq!(discards[0].remote_path, "/remote/u.bin");
    assert!(store.take_ready_resume_targets(1400).is_empty());
    assert!(!store.is_stopping("u"));
}

#[test]
fn late_start_and_progress_do_not_reset_pause_or_cancel_intent() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("x", 1000), 1000);
    assert!(store.mark_paused("x", 1100).is_some());

    store.apply_sftp_event_at(&upload_start("x", 1000), 1200);
    store.apply_sftp_event_at(&upload_progress("x", 500, 1000, 50), 1300);
    let paused = store.task("x").expect("the paused transfer");
    assert_eq!(paused.status, TransferStatus::Paused);
    assert_eq!(paused.transferred, 0);

    assert_eq!(store.mark_cancelled("x", 1400), None);
    store.apply_sftp_event_at(&upload_start("x", 1000), 1500);
    store.apply_sftp_event_at(&upload_progress("x", 500, 1000, 50), 1600);
    let cancelled = store.task("x").expect("the cancelled transfer");
    assert_eq!(cancelled.status, TransferStatus::Cancelled);
    assert_eq!(cancelled.transferred, 0);

    store.apply_sftp_event_at(&upload_complete("x", false, true), 1700);
    assert_eq!(store.take_pending_discards().len(), 1);
    assert!(!store.is_stopping("x"));
}

#[test]
fn duplicate_download_completions_do_not_rewrite_a_top_level_download() {
    let mut store = TransferStore::new();
    assert!(store.register_download_file(
        "d",
        "tab",
        "d.bin",
        "/remote/d.bin",
        "/local/d.bin",
        1000,
    ));
    store.finish_download("d", Ok(()), 2000);
    let first = store.task("d").expect("the completed download");
    assert_eq!(first.status, TransferStatus::Completed);
    assert_eq!(first.end_ms, Some(2000));

    store.finish_download("d", Err("cancelled by user".to_owned()), 3000);
    store.apply_sftp_event_at(&download_complete("d", true, false), 3100);
    store.apply_sftp_event_at(&download_batch_complete("d"), 3200);
    let final_task = store.task("d").expect("the still completed download");
    assert_eq!(final_task.status, TransferStatus::Completed);
    assert_eq!(final_task.end_ms, Some(2000));
    assert!(final_task.error.is_none());
}

#[test]
fn removing_a_stopping_row_drops_its_deferred_retry() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("r", 1000), 1000);
    assert!(store.mark_paused("r", 1100).is_some());
    store.queue_resume("r");
    assert!(store.remove("r"));
    store.apply_sftp_event_at(&upload_complete("r", false, true), 1200);
    assert!(store.task("r").is_none());
    assert!(store.take_ready_resume_targets(1300).is_empty());
}

#[test]
fn prioritize_does_not_preempt_when_capacity_is_free() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("competing", 1000), 1000);
    store.apply_sftp_event_at(&upload_start("target", 1000), 1100);
    assert!(store.mark_paused("target", 1200).is_some());
    store.apply_sftp_event_at(&upload_complete("target", false, true), 1250);

    let plan = store
        .prioritize_transfer("target", 1300, true)
        .expect("a prioritizable paused target");
    assert!(plan.preempted.is_empty());
    assert!(plan.resume.is_some());
    assert_eq!(
        store.task("competing").map(|task| task.status),
        Some(TransferStatus::Transferring)
    );
}

#[test]
fn prioritize_preempts_only_the_newest_transferring_competitor() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("old", 1000), 1000);
    store.apply_sftp_event_at(&upload_start("new", 1000), 1200);
    store.apply_sftp_event_at(&upload_start("target", 1000), 1300);
    assert!(store.mark_paused("target", 1400).is_some());
    store.apply_sftp_event_at(&upload_complete("target", false, true), 1450);

    let plan = store
        .prioritize_transfer("target", 1500, false)
        .expect("a prioritizable paused target");
    assert_eq!(plan.preempted.len(), 1);
    assert_eq!(plan.preempted[0].0, "new");
    assert_eq!(
        store.task("old").map(|task| task.status),
        Some(TransferStatus::Transferring)
    );
    assert_eq!(
        store.task("new").map(|task| task.status),
        Some(TransferStatus::Paused)
    );
}

#[test]
fn preempted_transfer_resumes_after_high_priority_finishes() {
    for outcome in 0..3 {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_start("high", 1000), 1000);
        store.apply_sftp_event_at(&upload_start("other", 1000), 1100);
        assert!(store.mark_paused("high", 1200).is_some());
        store.apply_sftp_event_at(&upload_complete("high", false, true), 1250);

        let plan = store
            .prioritize_transfer("high", 1300, false)
            .expect("a prioritizable paused target");
        assert_eq!(plan.preempted.len(), 1);
        assert_eq!(plan.preempted[0].0, "other");
        assert!(plan.resume.is_some());

        store.apply_sftp_event_at(&upload_start("high", 1000), 1350);
        match outcome {
            0 => store.apply_sftp_event_at(&upload_complete("high", true, false), 1400),
            1 => store.apply_sftp_event_at(&upload_complete("high", false, true), 1400),
            _ => store.apply_sftp_event_at(&upload_complete("high", false, false), 1400),
        };
        let _ = store.take_auto_resume_targets();

        store.apply_sftp_event_at(&upload_complete("other", false, true), 1500);
        let resumptions = store.take_ready_resume_targets(1600);
        assert_eq!(resumptions.len(), 1, "outcome {outcome}");
        assert!(matches!(
            resumptions[0],
            (ref id, TransferRetry::UploadFile { .. }) if id == "other"
        ));
    }
}

#[test]
fn pause_all_blocks_auto_resume_for_already_preempted_tasks() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("high", 1000), 1000);
    store.apply_sftp_event_at(&upload_start("other", 1000), 1100);
    assert!(store.mark_paused("high", 1200).is_some());
    store.apply_sftp_event_at(&upload_complete("high", false, true), 1250);

    let plan = store
        .prioritize_transfer("high", 1300, false)
        .expect("a prioritizable paused target");
    assert_eq!(plan.preempted.len(), 1);
    assert_eq!(plan.preempted[0].0, "other");

    let _ = store.mark_all_paused(1400);
    store.apply_sftp_event_at(&upload_complete("other", false, true), 1500);
    store.apply_sftp_event_at(&upload_complete("high", false, true), 1550);

    assert!(store.take_auto_resume_targets().is_empty());
    assert!(store.take_ready_resume_targets(1600).is_empty());
    assert_eq!(
        store.task("other").map(|task| task.status),
        Some(TransferStatus::Paused)
    );
}
