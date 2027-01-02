//! Tests for the manual ZMODEM control services, driven directly through the
//! same maps the Tauri commands and the GPUI client hand them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::sync::{Mutex as TokioMutex, mpsc, watch};

use super::*;
use crate::core::state::{ActiveSsh, AtomicTerminalSize, PtySession};
use crate::core::state::{ZmodemArmedSend, ZmodemTabHandle};
use crate::events::EventSink;
use crate::events::recording::RecordingEventSink;
use crate::session::recording::RecordingSessionSink;
use crate::terminal::io_batcher::OutputFlow;
use crate::terminal::output::TerminalOutput;
use crate::terminal::types::PtyInput;

/// A runtime for the session handles. Nothing is entered on the test thread,
/// so the services may keep using their blocking map reads.
fn runtime() -> Runtime {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("build test runtime")
}

fn output() -> TerminalOutput {
    TerminalOutput::new(
        Arc::new(|_bytes: Vec<u8>| Ok(())),
        Arc::new(OutputFlow::default()),
    )
}

/// A session whose SSH input arrives on the returned channel.
fn connected(
    runtime: &Runtime,
    session_nonce: u32,
) -> (PtySession, mpsc::UnboundedReceiver<Vec<u8>>) {
    let (input_tx, input_rx) = mpsc::unbounded_channel();
    let (resize_tx, _) = mpsc::unbounded_channel();
    let active = ActiveSession::Ssh(ActiveSsh {
        monitor: Default::default(),
        input: PtyInput::over_channel(input_tx.clone()),
        input_tx,
        resize_tx,
        task: runtime.spawn(async {}),
        output_tail: Default::default(),
        encoding: Default::default(),
    });
    (session(runtime, session_nonce, active), input_rx)
}

fn session(runtime: &Runtime, session_nonce: u32, active: ActiveSession) -> PtySession {
    let (stop_tx, _) = watch::channel(false);
    PtySession {
        pid: 0,
        session_nonce,
        active: Arc::new(TokioMutex::new(Some(active))),
        stop_tx,
        supervisor: runtime.spawn(async {}),
        size: Arc::new(AtomicTerminalSize::new(24, 80)),
        output: output(),
        sink: Arc::new(RecordingSessionSink::default()),
        tasks: Default::default(),
        serial_view: None,
    }
}

fn session_map(session: PtySession) -> PtyMap {
    let sessions: PtyMap = Default::default();
    sessions
        .blocking_write()
        .insert(format!("tab-{}", session.session_nonce), session);
    sessions
}

fn tab_id(session_nonce: u32) -> String {
    format!("tab-{session_nonce}")
}

fn handle(session_nonce: u32) -> ZmodemTabHandle {
    ZmodemTabHandle {
        session_nonce,
        transfer_id: String::new(),
        cancel_requested: Arc::new(AtomicBool::new(false)),
    }
}

fn armed(session_nonce: u32) -> (ZmodemArmedSend, std::sync::mpsc::Sender<Vec<u8>>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let entry = ZmodemArmedSend {
        session_nonce,
        incoming_rx: rx,
        active: Arc::new(TokioMutex::new(None)),
    };
    (entry, tx)
}

fn cancel_input(session_nonce: u32) -> ZmodemCancelInput {
    ZmodemCancelInput {
        tab_id: tab_id(session_nonce),
        session_nonce,
    }
}

fn arm_input(session_nonce: u32) -> ZmodemArmManualDetectInput {
    ZmodemArmManualDetectInput {
        tab_id: tab_id(session_nonce),
        session_nonce,
    }
}

fn events() -> Arc<RecordingEventSink> {
    Arc::new(RecordingEventSink::default())
}

fn sink(events: &Arc<RecordingEventSink>) -> Arc<dyn EventSink> {
    events.clone()
}

#[test]
fn cancelling_an_idle_tab_changes_nothing() {
    let ptys: PtyMap = Default::default();
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();

    zmodem_cancel_service(ptys, zmodem.clone(), armed_sends.clone(), cancel_input(7))
        .expect("cancelling an idle tab succeeds");

    assert!(zmodem.read().expect("zmodem map").is_empty());
    assert!(armed_sends.lock().expect("armed map").is_empty());
}

#[test]
fn cancelling_a_stale_session_nonce_leaves_the_transfer_running() {
    let ptys: PtyMap = Default::default();
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();
    zmodem
        .write()
        .expect("zmodem map")
        .insert(tab_id(7), handle(7));

    zmodem_cancel_service(ptys, zmodem.clone(), armed_sends, cancel_input(6))
        .expect("a stale cancel succeeds");

    let map = zmodem.read().expect("zmodem map");
    let entry = map.get(&tab_id(7)).expect("the newer transfer stays");
    assert!(!entry.cancel_requested.load(Ordering::Relaxed));
}

#[test]
fn cancelling_an_armed_send_tears_down_both_registrations() {
    let ptys: PtyMap = Default::default();
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();
    zmodem
        .write()
        .expect("zmodem map")
        .insert(tab_id(7), handle(7));
    let (entry, _tx) = armed(7);
    armed_sends
        .lock()
        .expect("armed map")
        .insert(tab_id(7), entry);

    zmodem_cancel_service(ptys, zmodem.clone(), armed_sends.clone(), cancel_input(7))
        .expect("cancelling an armed send succeeds");

    assert!(zmodem.read().expect("zmodem map").is_empty());
    assert!(armed_sends.lock().expect("armed map").is_empty());
}

#[test]
fn cancelling_an_active_transfer_flags_it_and_aborts_the_peer() {
    let runtime = runtime();
    let (session, mut input_rx) = connected(&runtime, 7);
    let ptys = session_map(session);
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();
    let entry = handle(7);
    let cancel_requested = entry.cancel_requested.clone();
    zmodem.write().expect("zmodem map").insert(tab_id(7), entry);

    zmodem_cancel_service(ptys, zmodem.clone(), armed_sends, cancel_input(7))
        .expect("cancelling an active transfer succeeds");

    assert!(cancel_requested.load(Ordering::Relaxed));
    assert!(
        zmodem.read().expect("zmodem map").contains_key(&tab_id(7)),
        "a running transfer owns its handle until it stops"
    );
    assert_eq!(
        input_rx.try_recv().expect("the abort sequence is written"),
        crate::zmodem::session::abort_sequence()
    );
}

#[test]
fn arming_manual_detect_sets_the_one_shot_flag() {
    let runtime = runtime();
    let (session, _input_rx) = connected(&runtime, 7);
    let ptys = session_map(session);
    let manual: ZmodemManualDetectMap = Default::default();
    let flag = Arc::new(AtomicBool::new(false));
    manual
        .lock()
        .expect("manual detect map")
        .insert(tab_id(7), flag.clone());

    zmodem_arm_manual_detect_service(ptys, manual, arm_input(7))
        .expect("arming manual detect succeeds");

    assert!(flag.load(Ordering::Relaxed));
}

#[test]
fn arming_manual_detect_for_a_missing_session_is_refused() {
    let ptys: PtyMap = Default::default();
    let manual: ZmodemManualDetectMap = Default::default();
    let flag = Arc::new(AtomicBool::new(false));
    manual
        .lock()
        .expect("manual detect map")
        .insert(tab_id(7), flag.clone());

    let error = zmodem_arm_manual_detect_service(ptys, manual, arm_input(7))
        .expect_err("a missing session is refused");

    assert!(error.contains("not found"), "{error}");
    assert!(!flag.load(Ordering::Relaxed));
}

#[test]
fn starting_a_send_without_an_armed_session_is_refused() {
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();

    let error = zmodem_start_send_service(
        sink(&events()),
        zmodem,
        armed_sends,
        ZmodemStartSendInput {
            tab_id: tab_id(7),
            session_nonce: 7,
            local_paths: Vec::new(),
        },
    )
    .expect_err("nothing was armed for this tab");

    assert!(error.contains("No armed ZMODEM send"), "{error}");
}

#[test]
fn starting_a_send_without_an_armed_registration_keeps_the_maps() {
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();
    zmodem
        .write()
        .expect("zmodem map")
        .insert(tab_id(7), handle(7));

    let error = zmodem_start_send_service(
        sink(&events()),
        zmodem.clone(),
        armed_sends.clone(),
        ZmodemStartSendInput {
            tab_id: tab_id(7),
            session_nonce: 7,
            local_paths: Vec::new(),
        },
    )
    .expect_err("the tab has a handle but no armed send");

    assert!(error.contains("No armed ZMODEM send"), "{error}");
    assert!(zmodem.read().expect("zmodem map").contains_key(&tab_id(7)));
    assert!(armed_sends.lock().expect("armed map").is_empty());
}

#[test]
fn starting_a_send_with_no_paths_ends_the_session_and_clears_the_handle() {
    let events = events();
    let zmodem: ZmodemMap = Default::default();
    let armed_sends: ZmodemArmedSendMap = Default::default();
    let entry = handle(7);
    entry.cancel_requested.store(true, Ordering::Relaxed);
    zmodem.write().expect("zmodem map").insert(tab_id(7), entry);
    let (entry, trigger) = armed(7);
    armed_sends
        .lock()
        .expect("armed map")
        .insert(tab_id(7), entry);
    trigger.send(vec![0]).expect("queue the trigger bytes");

    zmodem_start_send_service(
        sink(&events),
        zmodem.clone(),
        armed_sends.clone(),
        ZmodemStartSendInput {
            tab_id: tab_id(7),
            session_nonce: 7,
            local_paths: Vec::new(),
        },
    )
    .expect("an empty send session starts");

    assert!(armed_sends.lock().expect("armed map").is_empty());
    assert!(
        wait_until(|| zmodem.read().expect("zmodem map").is_empty()),
        "the finished send session removes its handle"
    );
}

/// Waits for `condition` for a few seconds, for the state a send thread
/// changes on its own.
fn wait_until(condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    condition()
}
