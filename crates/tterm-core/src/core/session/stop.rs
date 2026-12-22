use crate::core::state::{
    ActiveSession, PtySession, ZmodemArmedSendMap, ZmodemManualDetectMap, ZmodemMap,
};
use std::sync::PoisonError;

/// The prompt broker, tab and runtime that identify the session being stopped.
pub struct StopPtyContext<'a> {
    /// Broker used to cancel prompts owned by the session.
    pub prompts: &'a crate::prompts::PromptBroker,
    /// Tab that owns the session.
    pub tab_id: &'a str,
    /// Runtime whose blocking pool tears down the OS child; a plain thread is
    /// used when no runtime handle was passed.
    pub runtime: Option<tokio::runtime::Handle>,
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
    let StopPtyContext {
        prompts,
        tab_id,
        runtime,
    } = context;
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

    // The active session's child lock or SSH task join can block the UI
    // thread, so the final teardown runs on a worker instead of inline.
    let active = session.active;
    let teardown = move || {
        if let Some(active) = active.blocking_lock().take() {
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
                ActiveSession::Serial(_) => {}
            }
        }
    };
    if let Some(runtime) = runtime {
        runtime.spawn_blocking(teardown);
    } else {
        std::thread::spawn(teardown);
    }
}
