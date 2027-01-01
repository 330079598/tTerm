//! Manual ZMODEM control both clients call: `zmodem_cancel` covers both
//! directions; `zmodem_start_send` starts an upload once the frontend has
//! resolved which local files to send in response to a
//! `zmodem-send-requested-{tabId}` event; `zmodem_arm_manual_detect` backs
//! the "Send/Receive Files via ZMODEM" keymap actions, the fallback for
//! when auto-detection is off or missed a trigger.
//!
//! Nothing here reads files or drives a protocol: a cancel only flags the
//! transfer and writes the abort sequence straight to the peer, and a start
//! hands the armed send session to its own thread.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use crate::core::state::{ActiveSession, PtyMap};
use crate::core::state::{ZmodemArmedSendMap, ZmodemManualDetectMap, ZmodemMap};
use crate::events::zmodem::{TransferEmitter, ZmodemEvent};
use crate::events::{AppEvent, EventSink};

/// The transfer a cancel request names.
pub struct ZmodemCancelInput {
    /// The tab whose transfer should stop.
    pub tab_id: String,
    /// The generation of that tab the request was made for.
    pub session_nonce: u32,
}

/// The upload a start request describes.
pub struct ZmodemStartSendInput {
    /// The tab whose armed send session this starts.
    pub tab_id: String,
    /// The generation of that tab the request was made for.
    pub session_nonce: u32,
    /// The local files to send, in the order the user picked them.
    pub local_paths: Vec<String>,
}

/// The tab a manual detect request arms.
pub struct ZmodemArmManualDetectInput {
    /// The tab whose next `rz`/`sz` invite should be honoured.
    pub tab_id: String,
    /// The generation of that tab the request was made for.
    pub session_nonce: u32,
}

/// Cancels an in-progress or armed-but-not-yet-started ZMODEM transfer for
/// `tab_id`: flags it so a running send/receive loop stops treating further
/// bytes as protocol on its next iteration, best-effort writes the standard
/// abort sequence straight to the peer so a real `rz`/`sz` notices
/// immediately instead of waiting out its own timeout, and — if a send was
/// armed but the user never finished picking files — tears down that
/// registration directly, since nothing is polling `cancel_requested` yet.
pub fn zmodem_cancel_service(
    pty_state: PtyMap,
    zmodem_state: ZmodemMap,
    armed_send_state: ZmodemArmedSendMap,
    arguments: ZmodemCancelInput,
) -> Result<(), String> {
    let ZmodemCancelInput {
        tab_id,
        session_nonce,
    } = arguments;

    {
        let map = zmodem_state.read().unwrap_or_else(PoisonError::into_inner);
        match map.get(&tab_id) {
            Some(handle) if handle.session_nonce == session_nonce => {
                handle.cancel_requested.store(true, Ordering::Relaxed);
            }
            _ => return Ok(()),
        }
    }

    {
        let mut armed = armed_send_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if armed
            .get(&tab_id)
            .is_some_and(|entry| entry.session_nonce == session_nonce)
        {
            armed.remove(&tab_id);
            zmodem_state
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&tab_id);
        }
    }

    let sessions = pty_state.blocking_read();
    if let Some(session) = sessions.get(&tab_id)
        && session.session_nonce == session_nonce
    {
        let mut active_guard = session.active.blocking_lock();
        match active_guard.as_mut() {
            Some(ActiveSession::Local(local)) => {
                let _ = local
                    .writer
                    .write_all(&crate::zmodem::session::abort_sequence());
            }
            Some(ActiveSession::Ssh(ssh)) => {
                let _ = ssh.input_tx.send(crate::zmodem::session::abort_sequence());
            }
            Some(ActiveSession::Serial(serial)) => {
                let _ = serial
                    .writer
                    .write_all(&crate::zmodem::session::abort_sequence());
            }
            Some(ActiveSession::Network(_)) | None => {}
        }
    }

    Ok(())
}

/// Starts sending `local_paths` in response to a `zmodem-send-requested`
/// event (an `rz`-style trigger already armed the tab — see `arm_send`).
/// Spawns a dedicated thread and returns immediately; progress flows back
/// through the same `zmodem-transfer-*-{tabId}` events the receive
/// direction uses.
pub fn zmodem_start_send_service(
    events: Arc<dyn EventSink>,
    zmodem_state: ZmodemMap,
    armed_send_state: ZmodemArmedSendMap,
    arguments: ZmodemStartSendInput,
) -> Result<(), String> {
    let ZmodemStartSendInput {
        tab_id,
        session_nonce,
        local_paths,
    } = arguments;

    let cancel_requested = {
        let map = zmodem_state.read().unwrap_or_else(PoisonError::into_inner);
        match map.get(&tab_id) {
            Some(handle) if handle.session_nonce == session_nonce => {
                handle.cancel_requested.clone()
            }
            _ => return Err(format!("No armed ZMODEM send session for tab {tab_id}")),
        }
    };

    let armed = {
        let mut map = armed_send_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match map.remove(&tab_id) {
            Some(armed) if armed.session_nonce == session_nonce => armed,
            _ => return Err(format!("No armed ZMODEM send session for tab {tab_id}")),
        }
    };

    let paths: Vec<PathBuf> = local_paths.into_iter().map(PathBuf::from).collect();
    let zmodem_map_for_thread = zmodem_state.clone();
    let emit_tab_id = tab_id.clone();
    let emit: TransferEmitter = Box::new(move |event| {
        let _ = events.emit(AppEvent::Zmodem(ZmodemEvent::Transfer {
            tab_id: emit_tab_id.clone(),
            event,
        }));
    });

    std::thread::spawn(move || {
        crate::zmodem::send::run(crate::zmodem::send::ZmodemSendParams {
            emit,
            tab_id,
            zmodem_map: zmodem_map_for_thread,
            incoming: armed.incoming_rx,
            active: armed.active,
            cancel_requested,
            paths,
        });
    });

    Ok(())
}

/// Forces ZMODEM detection on for `tab_id`'s very next `rz`/`sz` invite,
/// even if `zmodem_auto_detect_enabled` is off — the fallback for a user
/// who keeps auto-detect off but wants it for one transfer, or whose
/// trigger genuinely got missed. Consumed by that next trigger (or stays
/// armed indefinitely if none comes — this is an explicit, rare,
/// user-initiated action, not passive background scanning, so there's no
/// time limit to get right).
pub fn zmodem_arm_manual_detect_service(
    pty_state: PtyMap,
    manual_detect_state: ZmodemManualDetectMap,
    arguments: ZmodemArmManualDetectInput,
) -> Result<(), String> {
    let ZmodemArmManualDetectInput {
        tab_id,
        session_nonce,
    } = arguments;

    let sessions = pty_state.blocking_read();
    match sessions.get(&tab_id) {
        Some(session) if session.session_nonce == session_nonce => {}
        _ => return Err(format!("PTY session {tab_id} not found")),
    }

    if let Some(flag) = manual_detect_state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&tab_id)
    {
        flag.store(true, Ordering::Relaxed);
    }

    Ok(())
}

#[cfg(test)]
mod tests;
