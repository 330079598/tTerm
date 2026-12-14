//! The one input path a session exposes to typing, composers and broadcasts.
//!
//! Keyboard bytes and every injected payload take the same observer,
//! interceptor and write path, so no caller can reach the PTY without the
//! others. A paste reaches that path whole; the shared PTY input splits it for
//! pacing and Ctrl+C cancellation. The methods live here rather than in
//! `session.rs` to keep that file from growing with the input surface.

use super::Session;
use crate::terminal_demo::injection::{
    InjectionPayload, InjectionScope, InputInterceptor, InputObserver, ObserverId, encode_injection,
};

impl Session {
    /// Calls `observer` for bytes the user typed or pasted.
    ///
    /// The resume controller uses this to stop before its command reaches a
    /// prompt the user already started using. It never sees replies the model
    /// sends to a program, because those go through the parser write path.
    pub(crate) fn set_input_observer(&self, observer: InputObserver) {
        self.input_path.set_observer(observer);
    }

    /// Adds an observer beside the resume controller's, keeping that one.
    ///
    /// The password prompt counts typed characters here; the two observations
    /// must not replace each other.
    pub(crate) fn add_input_observer(&self, observer: InputObserver) -> ObserverId {
        self.input_path.add_observer(observer)
    }

    /// Stops one added observer, leaving the resume controller's in place.
    pub(crate) fn remove_input_observer(&self, id: ObserverId) {
        self.input_path.remove_observer(id);
    }

    /// Installs the interceptor that may take over interactive input.
    ///
    /// Live broadcast uses it to write the source and every target in
    /// lockstep; input scoped to this session never reaches it.
    pub(crate) fn set_input_interceptor(&self, interceptor: InputInterceptor) {
        self.input_path.set_interceptor(interceptor);
    }

    /// Removes the interceptor, so this session writes its own input again.
    pub(crate) fn clear_input_interceptor(&self) {
        self.input_path.clear_interceptor();
    }

    /// Encodes `payload` and sends it through the session's input path.
    ///
    /// Returns an error when the generation is gone.
    pub fn inject(
        &self,
        payload: InjectionPayload<'_>,
        scope: InjectionScope,
    ) -> Result<(), String> {
        let bytes = encode_injection(payload, self.bracketed_paste_mode());
        self.inject_bytes(&bytes, scope)
    }

    /// Sends bytes the client already encoded through the input path.
    pub(crate) fn inject_bytes(&self, bytes: &[u8], scope: InjectionScope) -> Result<(), String> {
        self.input_path.deliver(bytes, scope)
    }

    /// Writes bytes for this generation only, never for a broadcast.
    ///
    /// Agent resume composes its own line and types it at this session's
    /// prompt; like the SFTP drawer's `cd`, it must stay on one session. The
    /// bytes still take the observer and delivery path.
    pub(crate) fn write_input(&self, bytes: &[u8]) -> Result<(), String> {
        self.inject_bytes(bytes, InjectionScope::LocalOnly)
    }

    /// Whether the program in this generation asked for bracketed paste.
    pub(crate) fn bracketed_paste_mode(&self) -> bool {
        self.model()
            .modes()
            .contains(tterm_terminal::mode::Modes::BRACKETED_PASTE)
    }

    /// Submits an explicitly composed command through the shared input path.
    ///
    /// The command is encoded once with the current bracketed paste mode and
    /// gets its Enter from the composer, exactly as the compose bar sends it.
    pub fn submit_command(&self, text: &str) -> Result<(), String> {
        self.inject(
            InjectionPayload::ComposedCommand(text),
            InjectionScope::Interactive,
        )
    }

    /// Sends bytes through the session's local, SSH or serial channel.
    ///
    /// Keyboard and paste input take the same observer, interceptor and write
    /// path every injection uses, so the two cannot diverge.
    ///
    /// Enter is noted here first, because this is the one path typed keys and
    /// pastes take: a shell that sends no C mark (PowerShell, cmd) starts its
    /// command on Enter, exactly as the WebView's `handleEnter` does.
    pub fn input(&self) -> impl Fn(&[u8]) + 'static {
        let input_path = self.input_path.clone();
        let model = self.model();
        // A serial device that does not echo typed text needs the display to
        // show it; the write to the port goes through the same input path.
        let serial = self.serial.get().cloned();
        let state = self.state.clone();
        let session_nonce = self.key.session_nonce;
        move |bytes| {
            if bytes.contains(&b'\r') {
                model.note_command_enter();
            }
            if let Some(serial) = &serial
                && let Some(echoed) = serial.local_echo_bytes(bytes)
            {
                state.apply(session_nonce, &echoed);
            }
            let _ = input_path.deliver(bytes, InjectionScope::Interactive);
        }
    }
}
