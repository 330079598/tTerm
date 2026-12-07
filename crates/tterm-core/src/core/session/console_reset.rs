//! Soft-resets the console behind a local Windows session.
//!
//! The console a local Windows shell runs on interprets the shell's output
//! before xterm.js sees it, so clearing the client's own state cannot undo a
//! DEC line-drawing charset it adopted. The reset itself lives in
//! `crate::terminal::console_reset`; this module decides when it applies, so
//! both clients ask the same question.

use crate::core::arguments::ResetPtyConsoleInput;
use crate::core::state::{ActiveSession, PtyMap};

/// Soft-resets the console behind a local Windows session.
///
/// A no-op for SSH and serial sessions, on other platforms, and for a tab
/// whose session is gone or belongs to an older generation.
pub async fn reset_pty_console_service(
    state: PtyMap,
    input: ResetPtyConsoleInput,
) -> Result<(), String> {
    let ResetPtyConsoleInput {
        tab_id,
        session_nonce,
    } = input;
    let pid = {
        let map = state.read().await;
        let Some(session) = map.get(&tab_id) else {
            return Ok(());
        };
        if session.session_nonce != session_nonce
            || !matches!(*session.active.lock().await, Some(ActiveSession::Local(_)))
        {
            return Ok(());
        }
        session.pid
    };
    reset_local_console(pid).await
}

/// A ConPTY reports a pid once its shell is running; zero means it is not.
#[cfg(target_os = "windows")]
async fn reset_local_console(pid: u32) -> Result<(), String> {
    if pid == 0 {
        return Ok(());
    }
    crate::core::blocking::run_blocking(move || crate::terminal::console_reset::reset_console(pid))
        .await
}

/// Other platforms keep their whole terminal state in the client, so there is
/// no console to reset.
#[cfg(not(target_os = "windows"))]
async fn reset_local_console(_pid: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::state::AtomicTerminalSize;
    use crate::core::state::PtySession;
    use std::sync::Arc;
    use tokio::sync::{Mutex as TokioMutex, watch};

    fn output() -> crate::terminal::output::TerminalOutput {
        crate::terminal::output::TerminalOutput::new(
            Arc::new(|_bytes: Vec<u8>| Ok(())),
            Arc::new(crate::terminal::io_batcher::OutputFlow::default()),
        )
    }

    /// A session between connection attempts: the generation check runs
    /// before anything reaches a console, so such a session is enough.
    fn reconnecting(session_nonce: u32) -> PtySession {
        let (stop_tx, _) = watch::channel(false);
        PtySession {
            pid: 0,
            session_nonce,
            active: Arc::new(TokioMutex::new(None)),
            stop_tx,
            supervisor: tokio::spawn(async {}),
            size: Arc::new(AtomicTerminalSize::new(24, 80)),
            output: output(),
            sink: Arc::new(crate::session::recording::RecordingSessionSink::default()),
            tasks: Default::default(),
            serial_view: None,
        }
    }

    fn input(tab_id: &str, session_nonce: u32) -> ResetPtyConsoleInput {
        ResetPtyConsoleInput {
            tab_id: tab_id.to_string(),
            session_nonce,
        }
    }

    #[tokio::test]
    async fn console_reset_is_a_no_op_for_a_tab_that_is_gone() {
        let state: PtyMap = Arc::new(Default::default());
        assert!(
            reset_pty_console_service(state, input("closed-tab", 1))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn console_reset_is_a_no_op_for_an_older_session_nonce() {
        let state: PtyMap = Arc::new(Default::default());
        state
            .write()
            .await
            .insert("live-tab".to_string(), reconnecting(7));
        assert!(
            reset_pty_console_service(state, input("live-tab", 6))
                .await
                .is_ok()
        );
    }
}
