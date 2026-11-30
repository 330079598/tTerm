//! Asking before a quit that would lose something: running tunnels, or
//! changes to files opened from SFTP that were never uploaded.
//! The backend holds the exit and tells the UI what is at stake; the answer
//! comes back as `confirm_quit_app` or `cancel_quit_prompt`.

use crate::events::background::BackgroundEvent;
use crate::events::background::QuitBlockers;
use crate::events::{AppEvent, EventSink};

use std::sync::atomic::{AtomicBool, Ordering};

use crate::tunnel::manager::TunnelManager;

/// Tracks confirmation without holding the window or application lifetime.
#[derive(Default)]
pub struct ExitGuardState {
    /// The user agreed to quit despite what is at stake.
    confirmed: AtomicBool,
    /// A quit confirmation is on screen.
    prompt_open: AtomicBool,
}

impl ExitGuardState {
    pub fn cancel(&self) {
        self.prompt_open.store(false, Ordering::SeqCst);
    }

    /// Forgets an earlier confirmation so the next exit asks about the
    /// blockers that exist then. The window calls this after a failed final
    /// save when the user chooses to keep working.
    pub fn rearm(&self) {
        self.confirmed.store(false, Ordering::SeqCst);
        self.prompt_open.store(false, Ordering::SeqCst);
    }

    fn should_hold(&self, blockers: &QuitBlockers) -> bool {
        if blockers.is_empty() || self.confirmed.load(Ordering::SeqCst) {
            return false;
        }
        // Asking to quit again while the prompt is open means the user insists
        // (or the prompt could not be shown); never trap them in the app.
        !self.prompt_open.swap(true, Ordering::SeqCst)
    }
}

/// What a quit would end right now.
pub(crate) fn blockers(tunnels: &TunnelManager, unuploaded_files: &[String]) -> QuitBlockers {
    QuitBlockers {
        tunnels: tunnels.active_count(),
        unuploaded_files: unuploaded_files.to_vec(),
    }
}

/// Holds an exit while the UI confirms the current blockers.
pub(crate) fn hold_exit_for_confirmation(
    state: &ExitGuardState,
    blockers: QuitBlockers,
    events: &dyn EventSink,
) -> bool {
    emit_confirmation(state, blockers, events)
}

fn emit_confirmation(
    state: &ExitGuardState,
    blockers: QuitBlockers,
    events: &dyn EventSink,
) -> bool {
    let hold = state.should_hold(&blockers);
    if hold {
        let _ = events.emit(AppEvent::Background(BackgroundEvent::QuitRequested(
            blockers,
        )));
    }
    hold
}

pub fn confirm(state: &ExitGuardState, context: &super::quit::QuitContext) {
    state.confirmed.store(true, Ordering::SeqCst);
    super::quit::quit(context);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_is_held_once_while_something_is_at_stake() {
        let state = ExitGuardState::default();
        assert!(
            !state.should_hold(&QuitBlockers::default()),
            "nothing at stake"
        );

        let tunnels = QuitBlockers {
            tunnels: 2,
            ..QuitBlockers::default()
        };
        assert!(state.should_hold(&tunnels), "first attempt asks the user");
        assert!(!state.should_hold(&tunnels), "insisting lets the app quit");

        state.prompt_open.store(false, Ordering::SeqCst);
        assert!(state.should_hold(&tunnels), "cancelling re-arms the prompt");

        state.confirmed.store(true, Ordering::SeqCst);
        assert!(!state.should_hold(&tunnels), "confirmed");
    }

    #[test]
    fn rearming_a_confirmed_exit_asks_about_the_latest_blockers() {
        let state = ExitGuardState::default();
        let first = QuitBlockers {
            tunnels: 1,
            ..QuitBlockers::default()
        };
        assert!(state.should_hold(&first));
        state.confirmed.store(true, Ordering::SeqCst);
        assert!(!state.should_hold(&first), "the user already confirmed");

        state.rearm();
        let latest = QuitBlockers {
            unuploaded_files: vec!["latest.conf".to_string()],
            ..QuitBlockers::default()
        };
        assert!(
            state.should_hold(&latest),
            "the next exit must ask about what is at stake now"
        );
        assert!(
            !state.should_hold(&latest),
            "a repeat in the same exit still goes ahead"
        );
    }

    #[test]
    fn files_not_uploaded_are_at_stake() {
        let files = QuitBlockers {
            unuploaded_files: vec!["nginx.conf".to_string()],
            ..QuitBlockers::default()
        };
        assert!(!files.is_empty());
        assert!(ExitGuardState::default().should_hold(&files));
    }
}

#[cfg(test)]
#[path = "exit_guard_legacy_tests.rs"]
mod legacy_contract_tests;
