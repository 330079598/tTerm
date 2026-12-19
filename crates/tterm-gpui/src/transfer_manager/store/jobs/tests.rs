//! Pure tests for transfer job payloads, restoration and persistence plans.

use serde_json::{Value, json};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::upload::{
    UploadItemCompleteEvent, UploadItemProgressEvent, UploadItemStartEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::view::transfer::{TransferDirection, TransferStatus};
use tterm_core::transfer_jobs::{
    STATE_CANCELLED, STATE_COMPLETED, STATE_FAILED, STATE_PAUSED, STATE_PENDING, STATE_RUNNING,
    STATE_TRANSFERRING, TransferJob,
};

use super::*;
use crate::transfer_manager::store::{TransferRetry, TransferStore, TransferTask};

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

fn upload_progress(id: &str, transferred: u64, total: u64) -> SftpEvent {
    SftpEvent::UploadProgress {
        tab_id: "tab".to_owned(),
        payload: UploadItemProgressEvent {
            transfer_id: id.to_owned(),
            local_path: format!("/local/{id}.bin"),
            transferred,
            total,
            progress: (transferred * 100 / total.max(1)) as u32,
            resumed_from: 0,
            parallelism: 2,
            completed_chunks: 1,
            chunk_count: 2,
        },
    }
}

fn upload_complete(id: &str, success: bool, cancelled: bool, error: Option<&str>) -> SftpEvent {
    SftpEvent::UploadItemComplete {
        tab_id: "tab".to_owned(),
        payload: UploadItemCompleteEvent {
            transfer_id: id.to_owned(),
            error: error.map(str::to_owned),
            local_path: format!("/local/{id}.bin"),
            remote_path: format!("/remote/{id}.bin"),
            cancelled,
            success,
            skipped: false,
        },
    }
}

fn sample_task() -> TransferTask {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("u", 1000), 1000);
    store.apply_sftp_event_at(&upload_progress("u", 400, 1000), 2000);
    store.task("u").expect("the running upload").clone()
}

#[test]
fn resume_payload_round_trips_every_variant_and_rejects_credentials() {
    let retries = [
        TransferRetry::UploadFile {
            tab_id: "tab-1".to_owned(),
            local_path: "/local/a.bin".to_owned(),
            remote_path: "/remote/a.bin".to_owned(),
        },
        TransferRetry::UploadBatch {
            tab_id: "tab-1".to_owned(),
            local_paths: vec!["/local/a.bin".to_owned(), "/local/b.bin".to_owned()],
            remote_base_path: "/remote/photos".to_owned(),
            conflict_policy: ConflictPolicy::Rename,
            skip_existing: Some(false),
        },
        TransferRetry::DownloadFile {
            tab_id: "tab-2".to_owned(),
            remote_path: "/remote/a.bin".to_owned(),
            local_path: "/local/a.bin".to_owned(),
        },
        TransferRetry::DownloadBatch {
            tab_id: "tab-2".to_owned(),
            remote_paths: vec!["/remote/a".to_owned(), "/remote/b".to_owned()],
            local_parent_path: "/local/docs".to_owned(),
            conflict_policy: Some(ConflictPolicy::Skip),
        },
    ];
    let expected_kinds = [
        "upload_file",
        "upload_batch",
        "download_file",
        "download_batch",
    ];
    for (retry, expected_kind) in retries.iter().zip(expected_kinds) {
        let encoded = retry
            .resume_payload_json()
            .expect("serialize the safe resume payload");
        let value: Value = serde_json::from_str(&encoded).expect("parse the payload JSON");
        assert_eq!(value["kind"], expected_kind);
        assert_eq!(retry.kind(), expected_kind);
        assert!(!encoded.to_ascii_lowercase().contains("password"));
        assert_eq!(
            TransferRetry::from_resume_payload_json(&encoded).expect("deserialize the payload"),
            *retry
        );
        let direct: TransferRetry =
            serde_json::from_str(&encoded).expect("derive deserialization round-trips");
        assert_eq!(direct, *retry);
    }

    let secret_key = json!({
        "kind": "upload_file",
        "tab_id": "tab-1",
        "local_path": "/local/a.bin",
        "remote_path": "/remote/a.bin",
        "password": "hunter2"
    });
    let error = TransferRetry::from_resume_payload_value(&secret_key)
        .expect_err("unknown credential fields must be rejected");
    assert!(
        error.contains("password") || error.contains("unknown field"),
        "{error}"
    );
    assert!(serde_json::from_value::<TransferRetry>(secret_key).is_err());

    let private_key_path = json!({
        "kind": "upload_file",
        "tab_id": "tab-1",
        "local_path": "-----BEGIN OPENSSH PRIVATE KEY-----",
        "remote_path": "/remote/a.bin"
    });
    assert!(
        TransferRetry::from_resume_payload_value(&private_key_path).is_err(),
        "private key material must never round-trip"
    );
}

#[test]
fn unfinished_tasks_convert_to_jobs_and_finished_tasks_do_not() {
    let task = sample_task();
    let job = task
        .to_transfer_job(3000)
        .expect("convert the task")
        .expect("an unfinished task has a job");
    assert_eq!(job.job_id, "u");
    assert_eq!(job.kind, "upload");
    assert_eq!(job.connection_ref, "tab");
    assert_eq!(job.local_path, "/local/u.bin");
    assert_eq!(job.remote_path, "/remote/u.bin");
    assert_eq!(job.state, STATE_TRANSFERRING);
    assert_eq!(job.created_at, 1000);
    assert_eq!(job.updated_at, 3000);
    let payload = job.payload().expect("the stored payload is valid JSON");
    assert_eq!(payload["kind"], "upload_file");
    assert_eq!(payload["file_size"], 1000);
    assert_eq!(payload["transferred"], 400);
    assert_eq!(payload["parallelism"], 2);

    let mut store = TransferStore::new();
    assert_eq!(store.restore_jobs(&[job], 4000), 1);
    let restored = store.task("u").expect("the restored upload");
    assert_eq!(restored.status, TransferStatus::Paused);
    assert_eq!(restored.direction, TransferDirection::Upload);
    assert_eq!(restored.file_size, 1000);
    assert_eq!(restored.transferred, 400);
    assert_eq!(restored.retry, task.retry);

    let mut completed_store = TransferStore::new();
    completed_store.apply_sftp_event_at(&upload_start("done", 100), 1000);
    completed_store.apply_sftp_event_at(&upload_complete("done", true, false, None), 1100);
    let completed = completed_store.task("done").expect("the completed upload");
    assert_eq!(completed.status, TransferStatus::Completed);
    assert_eq!(
        completed.to_transfer_job(2000).expect("convert completed"),
        None
    );

    let mut failed_store = TransferStore::new();
    failed_store.apply_sftp_event_at(&upload_start("bad", 100), 1000);
    failed_store.apply_sftp_event_at(
        &upload_complete("bad", false, false, Some("permission denied")),
        1100,
    );
    let failed = failed_store.task("bad").expect("the failed upload");
    assert_eq!(failed.status, TransferStatus::Failed);
    assert_eq!(failed.to_transfer_job(2000).expect("convert failed"), None);

    let mut cancelled_store = TransferStore::new();
    cancelled_store.apply_sftp_event_at(&upload_start("stop", 100), 1000);
    cancelled_store.mark_cancelled("stop", 1100);
    let cancelled = cancelled_store.task("stop").expect("the cancelled upload");
    assert_eq!(cancelled.status, TransferStatus::Cancelled);
    assert_eq!(
        cancelled.to_transfer_job(2000).expect("convert cancelled"),
        None
    );
}

#[test]
fn restore_pauses_unfinished_rows_and_skips_finished_rows() {
    let task = sample_task();
    let base_job = task
        .to_transfer_job(3000)
        .expect("convert the task")
        .expect("the unfinished task has a job");

    for state in [
        STATE_RUNNING,
        STATE_PENDING,
        STATE_TRANSFERRING,
        STATE_PAUSED,
    ] {
        let mut job = base_job.clone();
        job.state = state.to_owned();
        let mut store = TransferStore::new();
        assert_eq!(
            store.restore_jobs(&[job], 9000),
            1,
            "state {state} restores"
        );
        let restored = store.task("u").expect("the restored upload");
        assert_eq!(restored.status, TransferStatus::Paused);
        assert_eq!(restored.direction, TransferDirection::Upload);
        assert_eq!(restored.local_path, "/local/u.bin");
        assert_eq!(restored.remote_path, "/remote/u.bin");
        assert_eq!(restored.file_size, 1000);
        assert_eq!(restored.transferred, 400);
        assert_eq!(restored.retry, task.retry);
        assert_eq!(restored.end_ms, Some(9000));
        assert!(!store.has_active());
        assert!(!store.is_stopping("u"));
        assert!(store.resume_target("u").is_some());
        assert!(store.take_pending_discards().is_empty());
        assert!(store.take_persistence_changes().is_empty());
    }

    for state in [STATE_COMPLETED, STATE_FAILED, STATE_CANCELLED] {
        let mut job = base_job.clone();
        job.state = state.to_owned();
        let mut store = TransferStore::new();
        assert_eq!(
            store.restore_jobs(&[job], 9000),
            0,
            "state {state} is not restored"
        );
        assert!(store.task("u").is_none());
        assert!(!store.has_active());
    }

    let manual = TransferJob {
        job_id: "manual".to_owned(),
        kind: "download".to_owned(),
        connection_ref: "tab-x".to_owned(),
        host_label: String::new(),
        local_path: "/local/manual.bin".to_owned(),
        remote_path: "/remote/manual.bin".to_owned(),
        payload_json: "{}".to_owned(),
        state: STATE_RUNNING.to_owned(),
        created_at: 100,
        updated_at: 100,
    };
    let mut store = TransferStore::new();
    assert_eq!(store.restore_jobs(&[manual], 500), 1);
    let restored = store
        .task("manual")
        .expect("the manually restored download");
    assert_eq!(restored.status, TransferStatus::Paused);
    assert_eq!(restored.direction, TransferDirection::Download);
    assert_eq!(restored.start_ms, 100);
    assert_eq!(
        restored.retry,
        Some(TransferRetry::DownloadFile {
            tab_id: "tab-x".to_owned(),
            remote_path: "/remote/manual.bin".to_owned(),
            local_path: "/local/manual.bin".to_owned(),
        })
    );
}

#[test]
fn persistence_changes_cover_new_pause_resume_and_cancel() {
    let mut store = TransferStore::new();
    store.apply_sftp_event_at(&upload_start("plan", 1000), 1000);
    let changes = store.take_persistence_changes();
    assert_eq!(changes.len(), 1, "a new task queues one upsert");
    match &changes[0] {
        TransferJobChange::Upsert(job) => {
            assert_eq!(job.job_id, "plan");
            assert_eq!(job.state, STATE_TRANSFERRING);
        }
        other => panic!("expected an upsert for the new task, got {other:?}"),
    }

    assert!(store.mark_paused("plan", 2000).is_some());
    let changes = store.take_persistence_changes();
    assert_eq!(changes.len(), 1, "pausing queues one update");
    match &changes[0] {
        TransferJobChange::Update(job) => {
            assert_eq!(job.job_id, "plan");
            assert_eq!(job.state, STATE_PAUSED);
        }
        other => panic!("expected an update for the paused task, got {other:?}"),
    }

    // Acknowledge the backend stop so the paused row can resume.
    store.apply_sftp_event_at(&upload_complete("plan", false, true, None), 2500);
    let _ = store.take_persistence_changes();

    store.prepare_resume("plan", 3000);
    assert_eq!(
        store.task("plan").map(|task| task.status),
        Some(TransferStatus::Pending)
    );
    let changes = store.take_persistence_changes();
    assert_eq!(changes.len(), 1, "resuming queues one update");
    match &changes[0] {
        TransferJobChange::Update(job) => {
            assert_eq!(job.job_id, "plan");
            assert_eq!(job.state, STATE_PENDING);
        }
        other => panic!("expected an update for the resumed task, got {other:?}"),
    }

    assert!(store.mark_cancelled("plan", 4000).is_some());
    assert_eq!(
        store.take_persistence_changes(),
        vec![TransferJobChange::Delete("plan".to_owned())]
    );
}

#[test]
fn completing_or_failing_a_task_queues_a_delete() {
    for failure in [None, Some("permission denied")] {
        let mut store = TransferStore::new();
        store.apply_sftp_event_at(&upload_start("final", 100), 1000);
        let _ = store.take_persistence_changes();

        store.apply_sftp_event_at(
            &upload_complete("final", failure.is_none(), false, failure),
            2000,
        );
        let task = store.task("final").expect("the finished upload");
        let expected_status = if failure.is_some() {
            TransferStatus::Failed
        } else {
            TransferStatus::Completed
        };
        assert_eq!(task.status, expected_status);
        assert_eq!(
            store.take_persistence_changes(),
            vec![TransferJobChange::Delete("final".to_owned())]
        );
        assert!(store.remove("final"));
        assert!(
            store.take_persistence_changes().is_empty(),
            "removing an already deleted job queues no second delete"
        );
    }
}

#[test]
fn restored_rows_are_known_to_the_persistence_plan() {
    let task = sample_task();
    let mut job = task
        .to_transfer_job(3000)
        .expect("convert the task")
        .expect("the unfinished task has a job");
    job.state = STATE_RUNNING.to_owned();
    let mut store = TransferStore::new();
    assert_eq!(store.restore_jobs(&[job], 4000), 1);
    assert!(store.take_persistence_changes().is_empty());

    store.prepare_resume("u", 5000);
    let changes = store.take_persistence_changes();
    match changes.as_slice() {
        [TransferJobChange::Update(updated)] => {
            assert_eq!(updated.job_id, "u");
            assert_eq!(updated.state, STATE_PENDING);
        }
        other => panic!("expected a single update after restoring, got {other:?}"),
    }
    assert!(store.remove("u"));
    assert_eq!(
        store.take_persistence_changes(),
        vec![TransferJobChange::Delete("u".to_owned())]
    );
}
