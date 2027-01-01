use crate::core::state::{
    ActiveSession, PtySession, ZmodemArmedSendMap, ZmodemManualDetectMap, ZmodemMap,
};
use std::sync::PoisonError;

/// The prompt broker and tab that identify the session being stopped.
pub struct StopPtyContext<'a> {
    /// Broker used to cancel prompts owned by the session.
    pub prompts: &'a crate::prompts::PromptBroker,
    /// Tab that owns the session.
    pub tab_id: &'a str,
}

/// Stops a PTY session, cancels its prompts, closes its output, and removes
/// its ZMODEM and supervisor state.
pub fn stop_pty_session(
    context: StopPtyContext<'_>,
    session: PtySession,
    zmodem_state: &ZmodemMap,
    zmodem_armed_send_state: &ZmodemArmedSendMap,
    zmodem_manual_detect_state: &ZmodemManualDetectMap,
) {
    let StopPtyContext { prompts, tab_id } = context;
    prompts.cancel_session(&crate::prompts::SessionKey {
        tab_id: tab_id.to_string(),
        session_nonce: session.session_nonce,
    });
    let _ = session.stop_tx.send(true);
    // Nobody will acknowledge this channel's output again.
    session.sink.close_output();

    // The peer's rz/sz process (if any) dies with this channel; a ZMODEM
    // session can't meaningfully survive it.
    zmodem_state
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(tab_id);
    zmodem_armed_send_state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(tab_id);
    zmodem_manual_detect_state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(tab_id);

    session.supervisor.abort();

    // Tear down inline when the lock is free so PTY file descriptors return to
    // the OS immediately; only a contended lock is handed to a plain thread so
    // the UI thread never blocks and teardown still runs even if a Tokio
    // runtime is already shutting down.
    if let Ok(mut guard) = session.active.try_lock() {
        if let Some(active) = guard.take() {
            drop(guard);
            drop_active_session(active);
        }
    } else {
        let active = session.active;
        std::thread::spawn(move || {
            if let Some(active) = active.blocking_lock().take() {
                drop_active_session(active);
            }
        });
    }
}

fn drop_active_session(active: ActiveSession) {
    match active {
        ActiveSession::Local(local) => {
            if let Ok(mut child) = local.child.lock() {
                let _ = child.kill();
            }
        }
        ActiveSession::Ssh(ssh) => {
            ssh.task.abort();
        }
        // Dropping it closes the port.
        ActiveSession::Network(_) | ActiveSession::Serial(_) => {}
    }
}
