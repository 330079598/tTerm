//! State that belongs to one terminal session generation.

use tterm_core::events::ssh::{SshConnectionProgressPayload, SshHostKeyPromptPayload};
use tterm_terminal::terminal_output_scanner::{TerminalOutputScanState, scan_terminal_output};

/// The connection status shown for a tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    /// The session is being opened.
    #[default]
    Connecting,
    /// The shell or SSH channel is ready.
    Connected,
    /// The session ended.
    Disconnected,
    /// An automatic reconnect is in progress.
    Reconnecting,
    /// Opening the session failed.
    Error,
}

/// What a session starts over on, keyed by its generation number.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionScopedState {
    session_nonce: u32,
    host_key_prompt: Option<SshHostKeyPromptPayload>,
    connection_state: ConnectionState,
    connection_progress: Option<SshConnectionProgressPayload>,
    start_error: Option<String>,
    /// Whether the SSH session ended and waits for a key to reconnect.
    waiting_for_reconnect: bool,
    /// Whether the local shell ended and waits for an explicit restart.
    waiting_for_local_restart: bool,
    /// Whether the last progress phase was `retrying`, so the `ready` that
    /// follows it shows the re-established banner.
    saw_retrying_phase: bool,
    /// The carry of the `[Connecting` scan across output chunks.
    output_scan: TerminalOutputScanState,
}

impl SessionScopedState {
    /// The default state of a session generation.
    pub fn new(session_nonce: u32) -> Self {
        Self {
            session_nonce,
            host_key_prompt: None,
            connection_state: ConnectionState::Connecting,
            connection_progress: None,
            start_error: None,
            waiting_for_reconnect: false,
            waiting_for_local_restart: false,
            saw_retrying_phase: false,
            output_scan: TerminalOutputScanState::default(),
        }
    }

    /// Starts over when the session generation changes.
    ///
    /// A view may receive a late prompt or progress event from the generation
    /// it just left. Setters check the generation, and this reset clears what
    /// the old generation left behind.
    pub fn begin(&mut self, session_nonce: u32) -> bool {
        if self.session_nonce == session_nonce {
            return false;
        }
        *self = Self::new(session_nonce);
        true
    }

    /// The generation these values belong to.
    pub fn session_nonce(&self) -> u32 {
        self.session_nonce
    }

    /// The host-key question waiting for an answer.
    pub fn host_key_prompt(&self) -> Option<&SshHostKeyPromptPayload> {
        self.host_key_prompt.as_ref()
    }

    /// The current connection status.
    pub fn connection_state(&self) -> ConnectionState {
        self.connection_state
    }

    /// The latest SSH progress message.
    pub fn connection_progress(&self) -> Option<&SshConnectionProgressPayload> {
        self.connection_progress.as_ref()
    }

    /// Why a local shell could not start.
    pub fn start_error(&self) -> Option<&str> {
        self.start_error.as_deref()
    }

    /// Whether the session closed and waits for a key to reconnect.
    pub fn waiting_for_reconnect(&self) -> bool {
        self.waiting_for_reconnect
    }

    /// Whether the local shell ended and waits for an explicit restart.
    pub fn waiting_for_local_restart(&self) -> bool {
        self.waiting_for_local_restart
    }

    /// Whether the last retry phase has not reached its `ready` yet.
    pub fn saw_retrying_phase(&self) -> bool {
        self.saw_retrying_phase
    }

    /// Sets or clears the press-any-key-to-reconnect wait.
    pub fn set_waiting_for_reconnect(&mut self, session_nonce: u32, waiting: bool) -> bool {
        if session_nonce != self.session_nonce || self.waiting_for_reconnect == waiting {
            return false;
        }
        self.waiting_for_reconnect = waiting;
        true
    }

    /// Sets or clears the wait for an explicit local shell restart.
    pub fn set_waiting_for_local_restart(&mut self, session_nonce: u32, waiting: bool) -> bool {
        if session_nonce != self.session_nonce || self.waiting_for_local_restart == waiting {
            return false;
        }
        self.waiting_for_local_restart = waiting;
        true
    }

    /// Sets or clears the `retrying` marker the next `ready` consumes.
    pub fn set_saw_retrying_phase(&mut self, session_nonce: u32, saw: bool) -> bool {
        if session_nonce != self.session_nonce || self.saw_retrying_phase == saw {
            return false;
        }
        self.saw_retrying_phase = saw;
        true
    }

    /// Applies one output chunk to the `[Connecting` fallback scan.
    ///
    /// Returns whether the fallback changed the connection status, so a lagging
    /// progress event still reaches the header. A chunk holding the cold-path
    /// `[Connecting` line means the session is opening; any other non-empty
    /// SSH output means the shell is answering, which is what `ptySession.ts`
    /// concludes from the same scan.
    pub fn record_output(&mut self, session_nonce: u32, text: &str, ssh: bool) -> bool {
        if session_nonce != self.session_nonce {
            return false;
        }
        let scanned = scan_terminal_output(&self.output_scan, text);
        self.output_scan = scanned.state;
        if scanned.connecting {
            return self.set_connection_state(session_nonce, ConnectionState::Connecting);
        }
        if ssh && !text.is_empty() {
            return self.set_connection_state(session_nonce, ConnectionState::Connected);
        }
        false
    }

    /// Sets or clears the host-key question for this generation.
    pub fn set_host_key_prompt(
        &mut self,
        session_nonce: u32,
        prompt: Option<SshHostKeyPromptPayload>,
    ) -> bool {
        if session_nonce != self.session_nonce {
            return false;
        }
        self.host_key_prompt = prompt;
        true
    }

    /// Sets the connection status for this generation.
    ///
    /// Returns whether the status actually changed, so callers do not act on a
    /// repeated progress message.
    pub fn set_connection_state(&mut self, session_nonce: u32, state: ConnectionState) -> bool {
        if session_nonce != self.session_nonce || self.connection_state == state {
            return false;
        }
        self.connection_state = state;
        true
    }

    /// Sets or clears the SSH progress message for this generation.
    pub fn set_connection_progress(
        &mut self,
        session_nonce: u32,
        progress: Option<SshConnectionProgressPayload>,
    ) -> bool {
        if session_nonce != self.session_nonce {
            return false;
        }
        self.connection_progress = progress;
        true
    }

    /// Sets or clears the local shell start failure for this generation.
    pub fn set_start_error(&mut self, session_nonce: u32, error: Option<String>) -> bool {
        if session_nonce != self.session_nonce {
            return false;
        }
        self.start_error = error;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{ConnectionState, SessionScopedState};

    #[test]
    fn duplicate_ready_markers_do_not_count_as_new_connections() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Connected));
        assert!(!state.set_connection_state(1, ConnectionState::Connected));
        assert_eq!(state.connection_state(), ConnectionState::Connected);
    }

    #[test]
    fn a_genuine_reconnect_counts_as_a_new_connection() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Connected));
        assert!(state.set_connection_state(1, ConnectionState::Reconnecting));
        assert!(state.set_connection_state(1, ConnectionState::Connected));
    }

    #[test]
    fn a_new_generation_forgets_the_reconnect_wait_and_retry_marker() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_waiting_for_reconnect(1, true));
        assert!(state.set_saw_retrying_phase(1, true));
        assert!(state.begin(2));
        assert!(!state.waiting_for_reconnect());
        assert!(!state.saw_retrying_phase());
        // A late event from the generation the view left changes nothing.
        assert!(!state.set_waiting_for_reconnect(1, true));
        assert!(!state.waiting_for_reconnect());
    }

    #[test]
    fn a_stale_generation_cannot_clear_the_current_reconnect_wait() {
        let mut state = SessionScopedState::new(7);
        assert!(state.set_waiting_for_reconnect(7, true));
        assert!(!state.set_waiting_for_reconnect(6, false));
        assert!(state.waiting_for_reconnect());
    }

    #[test]
    fn the_connecting_marker_flips_the_state_back_to_connecting() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Reconnecting));
        assert!(state.record_output(1, "[Connecting to host]", true));
        assert_eq!(state.connection_state(), ConnectionState::Connecting);
    }

    #[test]
    fn non_empty_ssh_output_marks_the_connection_connected() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Reconnecting));
        assert!(state.record_output(1, "user@host:~$", true));
        assert_eq!(state.connection_state(), ConnectionState::Connected);
    }

    #[test]
    fn local_output_never_claims_a_connection() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Disconnected));
        assert!(!state.record_output(1, "hello", false));
        assert_eq!(state.connection_state(), ConnectionState::Disconnected);
    }

    #[test]
    fn the_connecting_marker_survives_a_chunk_boundary() {
        let mut state = SessionScopedState::new(1);
        assert!(state.set_connection_state(1, ConnectionState::Connected));
        assert!(!state.record_output(1, "[Connect", true));
        assert!(state.record_output(1, "ing now]", true));
        assert_eq!(state.connection_state(), ConnectionState::Connecting);
    }
}
