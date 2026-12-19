use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::{oneshot, watch};

use super::{cleanup_ticket, forget_stopped, run_owned};
use crate::core::session::types::{PtyConnectionOptions, SessionPlan};
use crate::sftp::internal::transfer::{TransferDirection, TransferError, TransferOutcome};

fn outcome() -> TransferOutcome {
    TransferOutcome {
        resumed_from: 0,
        transferred: 0,
    }
}

fn unique_path(label: &str) -> String {
    format!("/tmp/tterm-owner-tests/{label}/{}", uuid::Uuid::new_v4())
}

fn plan(host: &str) -> SessionPlan {
    crate::core::session::normalize_connection(Some(PtyConnectionOptions {
        connection_type: Some("ssh".into()),
        host: Some(host.into()),
        username: Some("account".into()),
        ..Default::default()
    }))
    .unwrap()
}

fn server(host: &str) -> Arc<super::Server> {
    Arc::new(super::Server::from_plan(&plan(host)).unwrap())
}

#[tokio::test]
async fn cancelled_before_claim_is_never_polled() {
    let path = unique_path("pre-cancelled");
    let (cancel_tx, cancel_rx) = watch::channel(false);
    cancel_tx.send(true).unwrap();

    let polled = Arc::new(AtomicBool::new(false));
    let probe = polled.clone();
    let result = run_owned(
        TransferDirection::Upload,
        None,
        "pre-tab",
        "pre-id",
        &path,
        cancel_rx,
        async move {
            probe.store(true, Ordering::SeqCst);
            Ok::<_, TransferError>(outcome())
        },
    )
    .await;

    assert!(matches!(result, Err(TransferError::Cancelled)));
    assert!(!polled.load(Ordering::SeqCst));
    assert!(cleanup_ticket("pre-tab", "pre-id").is_none());
}

#[tokio::test]
async fn concurrent_same_path_is_rejected() {
    let path = unique_path("concurrent");
    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let first_path = path.clone();
    let first = tokio::spawn(async move {
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        run_owned(
            TransferDirection::Upload,
            Some(server("server.example")),
            "tab-a",
            "first",
            &first_path,
            cancel_rx,
            async move {
                let _ = started_tx.send(());
                let _ = release_rx.await;
                Ok::<_, TransferError>(outcome())
            },
        )
        .await
    });

    started_rx.await.unwrap();

    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let second = run_owned(
        TransferDirection::Upload,
        Some(server("SERVER.example")),
        "tab-b",
        "second",
        &path,
        cancel_rx,
        async move { Ok::<_, TransferError>(outcome()) },
    )
    .await;
    assert!(matches!(second, Err(TransferError::Failed(_))));

    let other = run_owned(
        TransferDirection::Upload,
        Some(server("other.example")),
        "tab-c",
        "third",
        &path,
        watch::channel(false).1,
        async { Err(TransferError::Cancelled) },
    )
    .await;
    assert!(matches!(other, Err(TransferError::Cancelled)));
    let ticket = cleanup_ticket("tab-c", "third").unwrap();
    ticket.verify_server(&plan("other.example")).unwrap();
    assert!(ticket.verify_server(&plan("server.example")).is_err());
    let mut changed = plan("other.example");
    changed.username = Some("other-account".into());
    assert!(ticket.verify_server(&changed).is_err());

    release_tx.send(()).unwrap();
    assert!(first.await.unwrap().is_ok());
    assert!(cleanup_ticket("tab-a", "first").is_none());
}

#[tokio::test]
async fn ticket_requires_same_tab_and_id() {
    let path = unique_path("ticket-owner");
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let result = run_owned(
        TransferDirection::Upload,
        None,
        "tab-owner",
        "stopped-id",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;
    assert!(matches!(result, Err(TransferError::Cancelled)));

    assert!(cleanup_ticket("other-tab", "stopped-id").is_none());
    assert!(cleanup_ticket("tab-owner", "other-id").is_none());

    // Claiming the ticket takes the record out of reach of forget_stopped and
    // refuses a second claim.
    let ticket = cleanup_ticket("tab-owner", "stopped-id").unwrap();
    assert!(cleanup_ticket("tab-owner", "stopped-id").is_none());
    assert!(!forget_stopped("tab-owner", "stopped-id"));
    drop(ticket);
    assert!(cleanup_ticket("tab-owner", "stopped-id").is_none());

    // A stopped record that was never ticketed is reclaimed by forget_stopped.
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let result = run_owned(
        TransferDirection::Upload,
        None,
        "tab-owner",
        "forget-id",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;
    assert!(matches!(result, Err(TransferError::Cancelled)));
    assert!(forget_stopped("tab-owner", "forget-id"));
    assert!(cleanup_ticket("tab-owner", "forget-id").is_none());
}

#[tokio::test]
async fn stopped_transfer_can_be_cleaned() {
    let path = unique_path("stopped-clean");
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let result = run_owned(
        TransferDirection::Upload,
        None,
        "tab-clean",
        "clean",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;
    assert!(matches!(result, Err(TransferError::Cancelled)));

    let ticket = cleanup_ticket("tab-clean", "clean").unwrap();
    assert_eq!(ticket.destination(), path.as_str());
    assert_eq!(ticket.tab_id(), "tab-clean");
    assert_eq!(ticket.transfer_id(), "clean");
    assert_eq!(ticket.direction(), TransferDirection::Upload);

    ticket.cleanup(async { Ok(()) }).await.unwrap();
    assert!(cleanup_ticket("tab-clean", "clean").is_none());
}

#[tokio::test]
async fn retry_invalidates_the_old_ticket() {
    let path = unique_path("stale-ticket");
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let _ = run_owned(
        TransferDirection::Upload,
        None,
        "tab-stale",
        "stale",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;
    let old = cleanup_ticket("tab-stale", "stale").unwrap();

    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let _ = run_owned(
        TransferDirection::Upload,
        None,
        "tab-stale",
        "stale",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;

    let polled = Arc::new(AtomicBool::new(false));
    let probe = polled.clone();
    let result = old
        .cleanup(async move {
            probe.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await;
    assert!(result.is_err());
    assert!(!polled.load(Ordering::SeqCst));

    assert!(forget_stopped("tab-stale", "stale"));
}

#[tokio::test]
async fn cleanup_holds_the_path_until_it_finishes() {
    let path = unique_path("cleanup-lock");
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let _ = run_owned(
        TransferDirection::Upload,
        None,
        "tab-lock",
        "lock",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;
    let ticket = cleanup_ticket("tab-lock", "lock").unwrap();

    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let cleanup_task = tokio::spawn(async move {
        ticket
            .cleanup(async move {
                let _ = started_tx.send(());
                let _ = release_rx.await;
                Ok(())
            })
            .await
    });

    started_rx.await.unwrap();

    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let blocked = run_owned(
        TransferDirection::Upload,
        None,
        "tab-lock",
        "blocked",
        &path,
        cancel_rx,
        async move { Ok::<_, TransferError>(outcome()) },
    )
    .await;
    assert!(matches!(blocked, Err(TransferError::Failed(_))));

    release_tx.send(()).unwrap();
    cleanup_task.await.unwrap().unwrap();

    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let allowed = run_owned(
        TransferDirection::Upload,
        None,
        "tab-lock",
        "after",
        &path,
        cancel_rx,
        async move { Ok::<_, TransferError>(outcome()) },
    )
    .await;
    assert!(allowed.is_ok());
}

#[tokio::test]
async fn dropping_a_running_transfer_releases_the_path() {
    let path = unique_path("drop-release");
    let (started_tx, started_rx) = oneshot::channel();
    let (_hold_tx, hold_rx) = oneshot::channel::<()>();
    let task_path = path.clone();
    let task = tokio::spawn(async move {
        let (_cancel_tx, cancel_rx) = watch::channel(false);
        run_owned(
            TransferDirection::Upload,
            None,
            "tab-drop",
            "drop",
            &task_path,
            cancel_rx,
            async move {
                let _ = started_tx.send(());
                let _ = hold_rx.await;
                Ok::<_, TransferError>(outcome())
            },
        )
        .await
    });

    started_rx.await.unwrap();
    task.abort();
    let _ = task.await;

    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let again = run_owned(
        TransferDirection::Upload,
        None,
        "tab-drop",
        "drop-2",
        &path,
        cancel_rx,
        async move { Ok::<_, TransferError>(outcome()) },
    )
    .await;
    assert!(again.is_ok());
    assert!(cleanup_ticket("tab-drop", "drop").is_none());
}

#[tokio::test]
async fn clearing_history_keeps_a_claimed_cleanup() {
    let path = unique_path("claimed-history");
    let (_cancel_tx, cancel_rx) = watch::channel(false);
    let _ = run_owned(
        TransferDirection::Upload,
        None,
        "tab-history",
        "history",
        &path,
        cancel_rx,
        async move { Err::<TransferOutcome, _>(TransferError::Cancelled) },
    )
    .await;

    let ticket = cleanup_ticket("tab-history", "history").unwrap();
    // The user clears the transfer history before the deletion runs.
    assert!(!forget_stopped("tab-history", "history"));

    let polled = Arc::new(AtomicBool::new(false));
    let probe = polled.clone();
    ticket
        .cleanup(async move {
            probe.store(true, Ordering::SeqCst);
            Ok(())
        })
        .await
        .unwrap();
    assert!(polled.load(Ordering::SeqCst));
    assert!(cleanup_ticket("tab-history", "history").is_none());
}

#[tokio::test]
async fn remote_paths_do_not_swallow_parents() {
    use super::{destination_key, normalize_posix};

    assert_eq!(normalize_posix("/a/./b/../c"), "/a/c");
    assert_eq!(normalize_posix("/../a"), "/a");
    assert_eq!(normalize_posix("../a"), "../a");
    assert_eq!(normalize_posix("../../a/../b"), "../../b");
    assert_eq!(
        destination_key(TransferDirection::Upload, "/a/./b/../c").await,
        "remote:/a/c"
    );
}

#[tokio::test]
async fn local_paths_share_one_key() {
    use super::destination_key;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let file = dir.join("file.bin");
    tokio::fs::write(&file, b"x").await.unwrap();

    let direct = destination_key(TransferDirection::Download, &file.to_string_lossy()).await;
    let noisy = destination_key(
        TransferDirection::Download,
        &format!("{}/./file.bin", dir.display()),
    )
    .await;
    assert_eq!(direct, noisy);
    assert!(direct.starts_with("local:"));

    let missing = dir.join("missing").join("nested.bin");
    let absent = destination_key(TransferDirection::Download, &missing.to_string_lossy()).await;
    assert!(absent.starts_with("local:"));
    assert!(absent.ends_with(&format!("missing{}nested.bin", std::path::MAIN_SEPARATOR)));
    tokio::fs::create_dir_all(missing.parent().unwrap())
        .await
        .unwrap();
    assert_eq!(
        absent,
        destination_key(TransferDirection::Download, &missing.to_string_lossy()).await
    );
}

#[cfg(unix)]
#[tokio::test]
async fn replacing_a_symlink_does_not_change_its_sibling_checkpoint_key() {
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("local");
    let target = temp.path().join("other");
    tokio::fs::write(&target, b"x").await.unwrap();
    let key = super::normalize_local(&dest.to_string_lossy()).await;
    tokio::fs::symlink(&target, &dest).await.unwrap();
    assert_eq!(key, super::normalize_local(&dest.to_string_lossy()).await);
}
