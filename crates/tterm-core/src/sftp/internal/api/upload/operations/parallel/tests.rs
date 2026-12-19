use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::Barrier;

use crate::events::AppEvent;
use crate::events::EventSink;
use crate::events::recording::RecordingEventSink;
use crate::events::sftp::SftpEvent;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::transfer::scheduler::MAX_CONCURRENT_TRANSFERS;
use crate::sftp::internal::types::TransferCancelMap;

use super::GroupOutcome;
use super::group_by_remote_path;
use super::queue_groups;
use super::schedule_groups;

fn plan_item(local_path: &str, remote_path: &str) -> UploadFilePlanItem {
    UploadFilePlanItem {
        file_name: local_path.to_string(),
        file_size: 1,
        local_path: local_path.to_string(),
        remote_dir: String::new(),
        remote_path: remote_path.to_string(),
    }
}

#[tokio::test]
async fn parallel_upload_keeps_same_path_files_in_order() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let worker = {
        let log = Arc::clone(&log);
        move |_index: usize, group: Vec<UploadFilePlanItem>| {
            let log = Arc::clone(&log);
            async move {
                let succeeded = group.len();
                for file in group {
                    log.lock().unwrap().push(file.local_path);
                    tokio::task::yield_now().await;
                }
                GroupOutcome {
                    succeeded,
                    ..GroupOutcome::default()
                }
            }
        }
    };
    let groups = group_by_remote_path(vec![
        plan_item("a1", "/remote/a"),
        plan_item("b1", "/remote/b"),
        plan_item("a2", "/remote/a"),
    ]);
    let outcome = schedule_groups(groups, worker).await;
    let order = log.lock().unwrap().clone();
    let a1 = order.iter().position(|entry| entry == "a1").unwrap();
    let a2 = order.iter().position(|entry| entry == "a2").unwrap();
    assert!(a1 < a2, "same remote path must upload in order");
    let result = outcome.finish().unwrap();
    assert_eq!(result.succeeded(), 3);
    assert_eq!(result.failed(), 0);
    assert!(!result.cancelled());
}

#[tokio::test]
async fn parallel_upload_runs_different_paths_concurrently() {
    let barrier = Arc::new(Barrier::new(2));
    let worker = {
        let barrier = Arc::clone(&barrier);
        move |_index: usize, group: Vec<UploadFilePlanItem>| {
            let barrier = Arc::clone(&barrier);
            async move {
                barrier.wait().await;
                GroupOutcome {
                    succeeded: group.len(),
                    ..GroupOutcome::default()
                }
            }
        }
    };
    let groups = group_by_remote_path(vec![
        plan_item("a", "/remote/a"),
        plan_item("b", "/remote/b"),
    ]);
    let outcome = tokio::time::timeout(Duration::from_secs(2), schedule_groups(groups, worker))
        .await
        .expect("parallel groups blocked on each other");
    assert_eq!(outcome.succeeded, 2);
    assert_eq!(outcome.failed, 0);
}

#[tokio::test]
async fn parallel_upload_accumulates_counts_and_returns_first_error() {
    let groups = group_by_remote_path(vec![
        plan_item("a", "/remote/a"),
        plan_item("b", "/remote/b"),
        plan_item("c", "/remote/c"),
    ]);
    let worker = |index: usize, group: Vec<UploadFilePlanItem>| async move {
        let mut outcome = GroupOutcome {
            succeeded: group.len(),
            ..GroupOutcome::default()
        };
        if index == 0 {
            outcome.failed = 1;
            outcome.record_error("first failure".to_string());
        }
        outcome
    };
    let outcome = schedule_groups(groups, worker).await;
    assert_eq!(outcome.succeeded, 3);
    assert_eq!(outcome.failed, 1);
    let error = outcome
        .finish()
        .err()
        .expect("a failed group must fail the run");
    assert_eq!(error, "first failure");
}

#[tokio::test]
async fn parallel_upload_queues_every_file_before_scheduling() {
    let record = RecordingEventSink::default();
    let events: Arc<dyn EventSink> = Arc::new(record.clone());
    let cancel = TransferCancelMap::default();
    let total = MAX_CONCURRENT_TRANSFERS + 2;
    let mut files = Vec::with_capacity(total);
    files.push(plan_item("same-1", "/remote/same"));
    files.push(plan_item("same-2", "/remote/same"));
    for index in 2..total {
        files.push(plan_item(
            &format!("file-{index}"),
            &format!("/remote/{index}"),
        ));
    }

    let groups = group_by_remote_path(files);
    assert_eq!(groups.len(), MAX_CONCURRENT_TRANSFERS + 1);
    assert_eq!(groups[0].len(), 2);
    let slot = super::super::UploadSlotRequest {
        has_directories: false,
        conflict_policy: Default::default(),
        skip_existing: None,
    };
    let mut queued = queue_groups(groups, &events, &cancel, "tab-1", &slot).await;

    let recorded = record.events();
    let starts: Vec<_> = recorded
        .iter()
        .filter_map(|event| match event {
            AppEvent::Sftp(SftpEvent::UploadItemStart { payload, .. }) => Some(payload),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), total);
    assert!(starts.iter().all(|start| start.queued));
    for group in &queued {
        for (item, transfer_id, _rx) in group {
            assert!(
                starts.iter().any(|start| {
                    start.transfer_id == *transfer_id && start.local_path == item.local_path
                }),
                "every queued file must be visible before scheduling"
            );
        }
    }

    let (item, transfer_id, rx) = queued
        .last_mut()
        .expect("queued groups must not be empty")
        .pop()
        .expect("the last group must hold a file");
    cancel
        .write()
        .await
        .get(&transfer_id)
        .expect("queued file must have a cancel sender")
        .send(true)
        .expect("cancelled receiver must still be held");

    let result = super::super::acquire_upload_paths_slot(
        &events,
        &cancel,
        "tab-1",
        &transfer_id,
        slot,
        std::slice::from_ref(&item),
        Some(rx),
    )
    .await;
    let batch = match result {
        Err(Ok(batch)) => batch,
        Ok(_) => panic!("a cancelled queued upload must not acquire a permit"),
        Err(Err(error)) => panic!("a cancelled queued upload must settle cleanly: {error}"),
    };
    assert!(batch.cancelled());
    assert_eq!(batch.failed(), 0);
    assert_eq!(batch.succeeded(), 0);
    assert!(!cancel.read().await.contains_key(&transfer_id));

    let recorded = record.events();
    let completes: Vec<_> = recorded
        .iter()
        .filter_map(|event| match event {
            AppEvent::Sftp(SftpEvent::UploadItemComplete { payload, .. }) => Some(payload),
            _ => None,
        })
        .collect();
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].transfer_id, transfer_id);
    assert!(completes[0].cancelled);
    assert!(!completes[0].success);
}

#[tokio::test]
async fn parallel_upload_retry_starts_with_a_fresh_signal() {
    let events: Arc<dyn EventSink> = Arc::new(RecordingEventSink::default());
    let cancel = TransferCancelMap::default();
    let (old_tx, old_rx) = tokio::sync::watch::channel(true);
    cancel.write().await.insert("retry-1".to_string(), old_tx);
    let item = plan_item("retry", "/remote/retry");
    let slot = super::super::UploadSlotRequest {
        has_directories: false,
        conflict_policy: Default::default(),
        skip_existing: None,
    };
    let new_rx =
        super::super::queue_upload_item(&events, &cancel, "tab-1", "retry-1", &item, &slot).await;
    assert!(!*new_rx.borrow());
    assert!(!new_rx.same_channel(&old_rx));
    let map = cancel.read().await;
    let sender = map
        .get("retry-1")
        .expect("new attempt must register a sender");
    assert!(sender.subscribe().same_channel(&new_rx));
    sender.send(true).expect("new receiver must still be held");
    drop(map);
    assert!(*new_rx.borrow());
}
