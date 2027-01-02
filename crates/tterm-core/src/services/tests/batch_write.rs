//! Integration tests for the batched PTY write through `AppServices`.
//!
//! Each test runs its body on a runtime of its own: the service fixture owns
//! a runtime too, and a runtime cannot be dropped from within an asynchronous
//! context, so the fixture drops after `block_on` has returned.

use crate::core::batch_write::{PtyWriteStatus, PtyWriteTarget};
use crate::core::state::{ActiveSession, ActiveSsh, AtomicTerminalSize, PtySession};
use crate::services::AppServices;
use crate::services::test_support;
use crate::session::recording::{RecordingSessionSink, SessionRecord};
use crate::terminal::io_batcher::OutputFlow;
use crate::terminal::output::TerminalOutput;
use crate::terminal::types::PtyInput;
use std::sync::Arc;
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as TokioMutex, mpsc, watch};

fn output() -> TerminalOutput {
    TerminalOutput::new(
        Arc::new(|_bytes: Vec<u8>| Ok(())),
        Arc::new(OutputFlow::default()),
    )
}

/// A session whose input arrives on the returned channel.
fn connected(
    session_nonce: u32,
    sink: Arc<RecordingSessionSink>,
) -> (PtySession, mpsc::UnboundedReceiver<Vec<u8>>) {
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (resize_tx, _) = mpsc::unbounded_channel();
    let active = ActiveSession::Ssh(ActiveSsh {
        monitor: Default::default(),
        input: PtyInput::over_channel(input_tx.clone()),
        input_tx,
        resize_tx,
        task: tokio::spawn(async {}),
        output_tail: Default::default(),
        encoding: Default::default(),
    });
    (
        session(session_nonce, sink, Arc::new(TokioMutex::new(Some(active)))),
        input_rx,
    )
}

/// A session that is between connection attempts.
fn reconnecting(session_nonce: u32, sink: Arc<RecordingSessionSink>) -> PtySession {
    session(session_nonce, sink, Arc::new(TokioMutex::new(None)))
}

fn session(
    session_nonce: u32,
    sink: Arc<RecordingSessionSink>,
    active: Arc<TokioMutex<Option<ActiveSession>>>,
) -> PtySession {
    let (stop_tx, _) = watch::channel(false);
    PtySession {
        pid: 0,
        session_nonce,
        active,
        stop_tx,
        supervisor: tokio::spawn(async {}),
        size: Arc::new(AtomicTerminalSize::new(24, 80)),
        output: output(),
        sink,
        tasks: Default::default(),
        serial_view: None,
    }
}

fn target(tab_id: &str, session_nonce: u32) -> PtyWriteTarget {
    PtyWriteTarget {
        tab_id: tab_id.to_string(),
        session_nonce,
    }
}

async fn install(app: &AppServices, tab_id: &str, session: PtySession) {
    app.session
        .ptys
        .write()
        .await
        .insert(tab_id.to_string(), session);
}

#[test]
fn ready_missing_and_stale_targets_are_reported_in_request_order() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let ready_sink = Arc::new(RecordingSessionSink::default());
        let stale_sink = Arc::new(RecordingSessionSink::default());
        let (ready, mut ready_input) = connected(7, ready_sink.clone());
        let (stale, mut stale_input) = connected(9, stale_sink.clone());
        install(&app.services, "ready", ready).await;
        install(&app.services, "stale", stale).await;

        let results = app
            .services
            .write_pty_batch(
                vec![target("missing", 1), target("ready", 7), target("stale", 8)],
                None,
                b"batch input".to_vec(),
            )
            .await;

        assert_eq!(results.len(), 3);
        assert_eq!(results[0].tab_id, "missing");
        assert_eq!(results[0].status, PtyWriteStatus::Missing);
        assert_eq!(results[1].tab_id, "ready");
        assert_eq!(results[1].status, PtyWriteStatus::Written);
        assert_eq!(results[2].tab_id, "stale");
        assert_eq!(results[2].status, PtyWriteStatus::Stale);
        assert_eq!(
            ready_input.recv().await.expect("ready input"),
            b"batch input"
        );
        assert!(stale_input.try_recv().is_err(), "a stale target got bytes");
        assert_eq!(ready_sink.records(), [SessionRecord::Input]);
        assert!(stale_sink.records().is_empty());
    });
}

#[test]
fn a_reconnecting_target_is_reported_without_writing() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let sink = Arc::new(RecordingSessionSink::default());
        install(&app.services, "away", reconnecting(3, sink.clone())).await;

        let results = app
            .services
            .write_pty_batch(vec![target("away", 3)], None, b"ping".to_vec())
            .await;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].status, PtyWriteStatus::Reconnecting);
        assert!(sink.records().is_empty());
    });
}

#[test]
fn a_failed_guard_stops_every_target_write() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let guard_sink = Arc::new(RecordingSessionSink::default());
        let target_sink = Arc::new(RecordingSessionSink::default());
        let (guard, mut guard_input) = connected(7, guard_sink.clone());
        let (ready, mut ready_input) = connected(4, target_sink.clone());
        install(&app.services, "guard", guard).await;
        install(&app.services, "ready", ready).await;

        // The guard is stale, so the target must not receive the bytes either.
        let results = app
            .services
            .write_pty_batch(
                vec![target("ready", 4)],
                Some(target("guard", 6)),
                b"guarded".to_vec(),
            )
            .await;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].tab_id, "guard");
        assert_eq!(results[0].status, PtyWriteStatus::Stale);
        assert!(guard_input.try_recv().is_err(), "a stale guard got bytes");
        assert!(
            ready_input.try_recv().is_err(),
            "a target wrote without its guard"
        );
        assert!(guard_sink.records().is_empty());
        assert!(target_sink.records().is_empty());
    });
}

#[test]
fn a_reconnecting_guard_stops_every_target_write() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let target_sink = Arc::new(RecordingSessionSink::default());
        let (ready, mut ready_input) = connected(4, target_sink.clone());
        install(
            &app.services,
            "guard",
            reconnecting(3, Arc::new(RecordingSessionSink::default())),
        )
        .await;
        install(&app.services, "ready", ready).await;

        let results = app
            .services
            .write_pty_batch(
                vec![target("ready", 4)],
                Some(target("guard", 3)),
                b"guarded".to_vec(),
            )
            .await;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].status, PtyWriteStatus::Reconnecting);
        assert!(ready_input.try_recv().is_err());
        assert!(target_sink.records().is_empty());
    });
}

#[test]
fn a_writable_guard_is_written_before_the_targets() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let guard_sink = Arc::new(RecordingSessionSink::default());
        let target_sink = Arc::new(RecordingSessionSink::default());
        let (guard, mut guard_input) = connected(7, guard_sink.clone());
        let (ready, mut ready_input) = connected(4, target_sink.clone());
        install(&app.services, "guard", guard).await;
        install(&app.services, "ready", ready).await;

        let results = app
            .services
            .write_pty_batch(
                vec![target("ready", 4)],
                Some(target("guard", 7)),
                b"guarded".to_vec(),
            )
            .await;

        assert_eq!(results.len(), 2);
        assert_eq!(results[0].tab_id, "guard");
        assert_eq!(results[0].status, PtyWriteStatus::Written);
        assert_eq!(results[1].tab_id, "ready");
        assert_eq!(results[1].status, PtyWriteStatus::Written);
        assert_eq!(guard_input.recv().await.expect("guard input"), b"guarded");
        assert_eq!(ready_input.recv().await.expect("target input"), b"guarded");
        assert_eq!(
            guard_sink.records(),
            [SessionRecord::Input],
            "the sink records the guard's own write once"
        );
        assert_eq!(target_sink.records(), [SessionRecord::Input]);
    });
}

#[test]
fn a_guard_listed_as_a_target_is_written_once() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let sink = Arc::new(RecordingSessionSink::default());
        let (guard, mut input) = connected(7, sink.clone());
        install(&app.services, "guard", guard).await;

        let results = app
            .services
            .write_pty_batch(
                vec![target("guard", 7), target("guard", 7)],
                Some(target("guard", 7)),
                b"once".to_vec(),
            )
            .await;

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].status, PtyWriteStatus::Written);
        assert_eq!(input.recv().await.expect("guard input"), b"once");
        assert!(input.try_recv().is_err(), "the guard was written twice");
        assert_eq!(sink.records(), [SessionRecord::Input]);
    });
}

#[test]
fn empty_input_or_no_targets_writes_nothing() {
    let app = test_support::app();
    let runtime = Runtime::new().expect("test runtime");
    runtime.block_on(async {
        let sink = Arc::new(RecordingSessionSink::default());
        let (ready, mut input) = connected(4, sink.clone());
        install(&app.services, "ready", ready).await;

        assert!(
            app.services
                .write_pty_batch(vec![target("ready", 4)], None, Vec::new())
                .await
                .is_empty()
        );
        assert!(
            app.services
                .write_pty_batch(Vec::new(), None, b"input".to_vec())
                .await
                .is_empty()
        );
        assert!(input.try_recv().is_err());
        assert!(sink.records().is_empty());
    });
}
