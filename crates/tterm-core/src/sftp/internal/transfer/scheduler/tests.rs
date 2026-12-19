//! Scheduler tests pinning the strict channel budget, the wake-up rules when a
//! setting changes, and the pending-promotion bookkeeping.

use super::*;

fn req<'a>(tab_id: &'a str, id: &'a str, direction: TransferDirection) -> AcquireRequest<'a> {
    AcquireRequest {
        tab_id,
        id,
        batch_id: None,
        direction,
        priority: TransferPriority::Normal,
    }
}

fn pending_len(scheduler: &TransferScheduler) -> usize {
    scheduler
        .inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pending_priority
        .len()
}

fn waiter_count(scheduler: &TransferScheduler, tab_id: &str) -> usize {
    scheduler
        .inner
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .tabs
        .get(tab_id)
        .map_or(0, |tab| tab.waiters.len())
}

/// Spins the runtime until `tab_id` holds `count` waiters, so a test reads the
/// queue instead of racing the spawned tasks.
async fn wait_for_waiters(scheduler: &TransferScheduler, tab_id: &str, count: usize) {
    for _ in 0..64 {
        if waiter_count(scheduler, tab_id) == count {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("{tab_id} never reached {count} queued waiters");
}

#[tokio::test]
async fn a_one_channel_budget_runs_one_transfer_per_tab() {
    let scheduler = Arc::new(TransferScheduler::new(4));
    scheduler.apply_settings(4, 1, TransferDirectionPreference::Balanced);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");
    assert_eq!(permit1.channels(), 1);
    assert!(!scheduler.has_free_slot("tab-1"));
    assert!(scheduler.has_free_slot("tab-2"));

    let scheduler_task = Arc::clone(&scheduler);
    let queued = tokio::spawn(async move {
        let (_tx2, mut rx2) = watch::channel(false);
        scheduler_task
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
            .await
    });

    wait_for_waiters(&scheduler, "tab-1", 1).await;
    assert!(
        !queued.is_finished(),
        "one channel must not feed a second file"
    );

    drop(permit1);
    let permit2 = queued
        .await
        .expect("queue task")
        .expect("the second transfer starts once the first releases");
    assert_eq!(permit2.channels(), 1);
}

#[tokio::test]
async fn raising_the_channel_budget_wakes_every_waiter_that_fits() {
    let scheduler = Arc::new(TransferScheduler::new(4));
    scheduler.set_channel_budget(1);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");

    let order = Arc::new(Mutex::new(Vec::new()));
    let mut handles = Vec::new();
    for id in ["t2", "t3"] {
        let scheduler_task = Arc::clone(&scheduler);
        let order_task = Arc::clone(&order);
        handles.push(tokio::spawn(async move {
            let (_tx, mut rx) = watch::channel(false);
            let permit = scheduler_task
                .acquire(req("tab-1", id, TransferDirection::Upload), &mut rx)
                .await
                .expect("queued transfer");
            order_task.lock().unwrap().push((id, permit.channels()));
        }));
    }

    wait_for_waiters(&scheduler, "tab-1", 2).await;
    assert!(order.lock().unwrap().is_empty());

    scheduler.set_channel_budget(4);
    for handle in handles {
        handle.await.expect("queued task");
    }
    assert_eq!(*order.lock().unwrap(), vec![("t2", 1), ("t3", 1)]);
    drop(permit1);
}

#[tokio::test]
async fn lowering_the_budget_waits_for_running_transfers_to_release() {
    let scheduler = Arc::new(TransferScheduler::new(4));
    scheduler.apply_settings(4, 4, TransferDirectionPreference::Balanced);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");
    let (_tx2, mut rx2) = watch::channel(false);
    let permit2 = scheduler
        .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
        .await
        .expect("second transfer");
    assert_eq!(permit1.channels(), 1);
    assert_eq!(permit2.channels(), 1);

    scheduler.set_channel_budget(1);

    let scheduler_task = Arc::clone(&scheduler);
    let queued = tokio::spawn(async move {
        let (_tx3, mut rx3) = watch::channel(false);
        scheduler_task
            .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx3)
            .await
    });
    wait_for_waiters(&scheduler, "tab-1", 1).await;
    assert!(!queued.is_finished());

    drop(permit1);
    tokio::task::yield_now().await;
    assert!(
        !queued.is_finished(),
        "one channel is still held by the second transfer"
    );

    drop(permit2);
    let permit3 = queued
        .await
        .expect("queue task")
        .expect("the third transfer starts once every channel is free");
    assert_eq!(permit3.channels(), 1);
}

#[tokio::test]
async fn enforces_concurrency_per_tab_and_respects_prioritize() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first slot should be immediate");

    // A different tab gets its own independent slot immediately.
    let (_tx_other, mut rx_other) = watch::channel(false);
    let _permit_other = scheduler
        .acquire(
            req("tab-2", "other", TransferDirection::Upload),
            &mut rx_other,
        )
        .await
        .expect("other tab must not be blocked by tab-1");

    let order = Arc::new(Mutex::new(Vec::new()));

    let s2 = Arc::clone(&scheduler);
    let o2 = Arc::clone(&order);
    let h2 = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = s2
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx)
            .await
            .expect("t2 should acquire");
        o2.lock().unwrap().push("t2");
    });

    tokio::task::yield_now().await;

    let s3 = Arc::clone(&scheduler);
    let o3 = Arc::clone(&order);
    let h3 = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = s3
            .acquire(req("tab-1", "t3", TransferDirection::Download), &mut rx)
            .await
            .expect("t3 should acquire");
        o3.lock().unwrap().push("t3");
    });

    tokio::task::yield_now().await;
    assert!(scheduler.prioritize("t3"));

    drop(permit1);
    h3.await.unwrap();
    h2.await.unwrap();

    assert_eq!(*order.lock().unwrap(), vec!["t3", "t2"]);
}

#[tokio::test]
async fn respects_direction_preference() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    scheduler.set_direction_preference(TransferDirectionPreference::DownloadFirst);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "u1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first slot");

    let order = Arc::new(Mutex::new(Vec::new()));

    let s_up = Arc::clone(&scheduler);
    let o_up = Arc::clone(&order);
    let h_up = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = s_up
            .acquire(req("tab-1", "u2", TransferDirection::Upload), &mut rx)
            .await
            .expect("upload acquired");
        o_up.lock().unwrap().push("upload");
    });

    tokio::task::yield_now().await;

    let s_down = Arc::clone(&scheduler);
    let o_down = Arc::clone(&order);
    let h_down = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = s_down
            .acquire(req("tab-1", "d1", TransferDirection::Download), &mut rx)
            .await
            .expect("download acquired");
        o_down.lock().unwrap().push("download");
    });

    tokio::task::yield_now().await;
    drop(permit1);
    h_down.await.unwrap();
    h_up.await.unwrap();

    assert_eq!(*order.lock().unwrap(), vec!["download", "upload"]);
}

#[tokio::test]
async fn dynamically_budgets_channels_per_tab() {
    let scheduler = Arc::new(TransferScheduler::new(2));
    scheduler.set_channel_budget(4);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first slot");
    // One fair share of four channels across two slots.
    assert_eq!(permit1.channels(), 2);

    // The second concurrent file takes the other share, so the two stay
    // inside the tab's four channels.
    let (_tx2, mut rx2) = watch::channel(false);
    let permit2 = scheduler
        .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
        .await
        .expect("second slot");
    assert_eq!(permit2.channels(), 2);

    // Another tab still gets its own share of its own budget.
    let (_tx_b, mut rx_b) = watch::channel(false);
    let permit_b = scheduler
        .acquire(req("tab-2", "tb", TransferDirection::Upload), &mut rx_b)
        .await
        .expect("tab-2 slot");
    assert_eq!(permit_b.channels(), 2);

    // Once permit1 drops, a third file on tab-1 fits the freed channels.
    drop(permit1);
    let (_tx3, mut rx3) = watch::channel(false);
    let permit3 = scheduler
        .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx3)
        .await
        .expect("third slot");
    assert_eq!(permit3.channels(), 2);
    drop(permit2);
    drop(permit3);
    drop(permit_b);
}

#[tokio::test]
async fn cancelling_queued_waiter_unblocks_without_leaking_slot() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first slot");

    let (tx2, mut rx2) = watch::channel(false);
    let s2 = Arc::clone(&scheduler);
    let h2 = tokio::spawn(async move {
        s2.acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
            .await
    });

    tokio::task::yield_now().await;
    let _ = tx2.send(true);
    let res = h2.await.unwrap();
    assert!(matches!(res, Err(TransferError::Cancelled)));

    drop(permit1);
    let (_tx3, mut rx3) = watch::channel(false);
    let _permit3 = scheduler
        .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx3)
        .await
        .expect("slot must remain available");
}

#[tokio::test]
async fn aborting_woken_waiter_releases_slot_without_leak() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first slot");

    let s2 = Arc::clone(&scheduler);
    let h2 = tokio::spawn(async move {
        let (_tx2, mut rx2) = watch::channel(false);
        let _permit2 = s2
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
            .await;
        std::future::pending::<()>().await;
    });

    tokio::task::yield_now().await;
    drop(permit1);
    h2.abort();
    let _ = h2.await;

    let (_tx3, mut rx3) = watch::channel(false);
    let _permit3 = scheduler
        .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx3)
        .await
        .expect("slot must be reclaimed when aborted waiter drops");
}

#[tokio::test]
async fn cancelling_before_queueing_returns_immediately() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (tx, mut rx) = watch::channel(false);
    tx.send(true).unwrap();

    let result = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx)
        .await;
    assert!(matches!(result, Err(TransferError::Cancelled)));
    assert!(scheduler.has_free_slot("tab-1"));
    assert!(scheduler.inner.lock().unwrap().tabs.is_empty());
}

#[tokio::test]
async fn cancelling_a_queued_waiter_removes_it() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");

    let (tx2, mut rx2) = watch::channel(false);
    let scheduler_task = Arc::clone(&scheduler);
    let queued = tokio::spawn(async move {
        scheduler_task
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
            .await
    });

    wait_for_waiters(&scheduler, "tab-1", 1).await;
    tx2.send(true).unwrap();
    let result = queued.await.expect("queue task");
    assert!(matches!(result, Err(TransferError::Cancelled)));

    {
        let state = scheduler.inner.lock().unwrap();
        let tab = state.tabs.get("tab-1").expect("the running tab stays");
        assert!(tab.waiters.is_empty(), "the cancelled waiter is gone");
        assert_eq!(tab.active, 1);
    }

    drop(permit1);
    assert!(scheduler.has_free_slot("tab-1"));
}

#[tokio::test]
async fn equal_priority_waiters_start_in_arrival_order() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let order = Arc::new(Mutex::new(Vec::new()));

    let (_tx0, mut rx0) = watch::channel(false);
    let first = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx0)
        .await
        .expect("first transfer");

    let mut handles = Vec::new();
    for id in ["t2", "t3", "t4"] {
        let scheduler_task = Arc::clone(&scheduler);
        let order_task = Arc::clone(&order);
        handles.push(tokio::spawn(async move {
            let (_tx, mut rx) = watch::channel(false);
            let _permit = scheduler_task
                .acquire(req("tab-1", id, TransferDirection::Upload), &mut rx)
                .await
                .expect("queued transfer");
            order_task.lock().unwrap().push(id);
        }));
    }
    wait_for_waiters(&scheduler, "tab-1", 3).await;
    assert!(order.lock().unwrap().is_empty());

    drop(first);
    for handle in handles {
        handle.await.expect("queued task");
    }
    assert_eq!(*order.lock().unwrap(), vec!["t2", "t3", "t4"]);
}

#[tokio::test]
async fn prioritizing_a_running_transfer_is_not_remembered() {
    let scheduler = Arc::new(TransferScheduler::new(2));

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");

    assert!(scheduler.prioritize("t1"), "a running transfer is found");
    assert_eq!(pending_len(&scheduler), 0);

    let (_tx2, mut rx2) = watch::channel(false);
    let batch_request = AcquireRequest {
        tab_id: "tab-2",
        id: "b1-file",
        batch_id: Some("b1"),
        direction: TransferDirection::Download,
        priority: TransferPriority::Normal,
    };
    let permit_batch = scheduler
        .acquire(batch_request, &mut rx2)
        .await
        .expect("batch file");
    assert!(scheduler.prioritize("b1"), "a running batch is found");
    assert_eq!(pending_len(&scheduler), 0);

    assert!(!scheduler.prioritize("ghost"));
    assert_eq!(pending_len(&scheduler), 1);
    assert!(scheduler.discard_pending_priority("ghost"));
    assert_eq!(pending_len(&scheduler), 0);

    drop(permit1);
    drop(permit_batch);
}

#[tokio::test]
async fn a_pending_promotion_applies_when_the_transfer_arrives() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let first = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");

    let order = Arc::new(Mutex::new(Vec::new()));

    let scheduler_task = Arc::clone(&scheduler);
    let order_task = Arc::clone(&order);
    let normal = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = scheduler_task
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx)
            .await
            .expect("normal transfer");
        order_task.lock().unwrap().push("t2");
    });
    wait_for_waiters(&scheduler, "tab-1", 1).await;

    assert!(!scheduler.prioritize("t3"), "t3 is not queued yet");

    let scheduler_task = Arc::clone(&scheduler);
    let order_task = Arc::clone(&order);
    let promoted = tokio::spawn(async move {
        let (_tx, mut rx) = watch::channel(false);
        let _permit = scheduler_task
            .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx)
            .await
            .expect("promoted transfer");
        order_task.lock().unwrap().push("t3");
    });
    wait_for_waiters(&scheduler, "tab-1", 2).await;
    assert_eq!(pending_len(&scheduler), 0, "arrival consumes the promotion");

    drop(first);
    normal.await.expect("normal task");
    promoted.await.expect("promoted task");
    assert_eq!(*order.lock().unwrap(), vec!["t3", "t2"]);
}

#[test]
fn pending_promotions_stay_bounded() {
    let scheduler = TransferScheduler::new(1);
    for index in 0..(MAX_PENDING_PRIORITY + 8) {
        assert!(
            !scheduler.prioritize(&format!("ghost-{index}")),
            "an id that is neither queued nor running is only remembered"
        );
    }
    assert_eq!(pending_len(&scheduler), MAX_PENDING_PRIORITY);
    scheduler.clear_pending_priority();
    assert_eq!(pending_len(&scheduler), 0);
}

#[tokio::test]
async fn a_leftover_channel_still_starts_the_next_transfer() {
    let scheduler = Arc::new(TransferScheduler::new(2));
    scheduler.apply_settings(2, 3, TransferDirectionPreference::Balanced);

    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("first transfer");
    assert_eq!(permit1.channels(), 2);

    // One channel is left after the full share, which is enough to start the
    // second file instead of leaving it queued behind the first.
    let (_tx2, mut rx2) = watch::channel(false);
    let permit2 = scheduler
        .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
        .await
        .expect("the leftover channel starts the second transfer");
    assert_eq!(permit2.channels(), 1);

    assert!(!scheduler.has_free_slot("tab-1"), "both slots are busy");
    drop(permit1);
    drop(permit2);
}

#[tokio::test]
async fn aborting_a_queued_future_removes_its_waiter_immediately() {
    let scheduler = Arc::new(TransferScheduler::new(1));
    let (_tx1, mut rx1) = watch::channel(false);
    let permit1 = scheduler
        .acquire(req("tab-1", "t1", TransferDirection::Upload), &mut rx1)
        .await
        .expect("running transfer");

    let scheduler_task = Arc::clone(&scheduler);
    let queued = tokio::spawn(async move {
        let (_tx2, mut rx2) = watch::channel(false);
        scheduler_task
            .acquire(req("tab-1", "t2", TransferDirection::Upload), &mut rx2)
            .await
    });
    wait_for_waiters(&scheduler, "tab-1", 1).await;

    queued.abort();
    let _ = queued.await;
    assert_eq!(
        waiter_count(&scheduler, "tab-1"),
        0,
        "an aborted queued future must not leave its waiter behind"
    );

    drop(permit1);
    let (_tx3, mut rx3) = watch::channel(false);
    let permit3 = scheduler
        .acquire(req("tab-1", "t3", TransferDirection::Upload), &mut rx3)
        .await
        .expect("the slot is intact");
    assert_eq!(permit3.channels(), scheduler.channel_budget());
}
