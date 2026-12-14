//! What a serial tab's bar keeps while its port is open.
//!
//! The line levels, the send bar's draft and the transfer protocol live here
//! rather than in the bar's entity, so the rendering modules only decide what
//! to draw and the state module only decides what a change means.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Entity, Task};
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::serial::history::{SerialSend, SerialSendMode};
use tterm_core::serial::xmodem::XmodemProtocol;

/// The shortest repeat interval a send bar accepts, which keeps a slow line
/// from falling behind.
pub(super) const MIN_REPEAT_MS: u64 = 10;
/// The interval a send bar starts with, in milliseconds.
pub(super) const DEFAULT_REPEAT_MS: u64 = 1000;

/// Everything one serial tab's bar remembers between frames.
pub(super) struct SerialBarState {
    /// The DTR level last set, unknown until the user sets it.
    pub(super) dtr: Option<bool>,
    /// The RTS level last set, unknown until the user sets it.
    pub(super) rts: Option<bool>,
    /// The connection progress the levels were set under: a reopened port
    /// reports new progress, which unsets both.
    pub(super) progress: Option<SshConnectionProgressPayload>,
    /// The generation the levels belong to.
    pub(super) session_nonce: u32,
    /// Whether the send bar is shown under the control bar.
    pub(super) show_send_bar: bool,
    /// Whether the send bar sends text the way typing does, or hex bytes.
    pub(super) mode: SerialSendMode,
    /// The send bar's text field, built when the bar is first shown.
    pub(super) input: Option<Entity<InputState>>,
    /// The repeat interval's field, built with the text field.
    pub(super) repeat_ms_input: Option<Entity<InputState>>,
    /// Whether Enter is appended to what is sent.
    pub(super) append_enter: bool,
    /// Whether what is sent is echoed into the terminal.
    pub(super) echo: bool,
    /// Whether the send bar repeats what it sends.
    pub(super) repeat: bool,
    /// Whether the repeat timer is running.
    pub(super) repeating: bool,
    /// The running repeat timer, cancelled when the bar stops it.
    pub(super) repeat_task: Option<Task<()>>,
    /// The connection's sends, newest first.
    pub(super) history: Vec<SerialSend>,
    /// Whether the history was asked for yet.
    pub(super) history_loaded: bool,
    /// Where ArrowUp has got to in the history; `None` is the text being
    /// typed.
    pub(super) history_index: Option<usize>,
    /// Whether the history menu is open.
    pub(super) history_menu_open: bool,
    /// Whether the menu is asking before it clears the history.
    pub(super) confirming_clear: bool,
    /// The protocol the file-transfer controls use.
    pub(super) protocol: XmodemProtocol,
}

impl SerialBarState {
    /// The state a freshly attached bar starts in.
    pub(super) fn new(session_nonce: u32, echo: bool) -> Self {
        Self {
            dtr: None,
            rts: None,
            progress: None,
            session_nonce,
            show_send_bar: false,
            mode: SerialSendMode::Text,
            input: None,
            repeat_ms_input: None,
            append_enter: true,
            echo,
            repeat: false,
            repeating: false,
            repeat_task: None,
            history: Vec::new(),
            history_loaded: false,
            history_index: None,
            history_menu_open: false,
            confirming_clear: false,
            protocol: XmodemProtocol::Ymodem,
        }
    }

    /// Unsets both line levels when the session or its progress changed.
    ///
    /// A reopened port, or a reconnect phase that reports new progress, knows
    /// nothing about the levels the previous attempt was set to, which is what
    /// `useSerialControls.ts` concludes from the progress object changing.
    pub(super) fn sync_levels(
        &mut self,
        session_nonce: u32,
        progress: Option<&SshConnectionProgressPayload>,
    ) -> bool {
        let progress = progress.cloned();
        if self.session_nonce == session_nonce && self.progress == progress {
            return false;
        }
        self.session_nonce = session_nonce;
        self.progress = progress;
        self.dtr = None;
        self.rts = None;
        true
    }

    /// Records a level the port accepted.
    pub(super) fn set_level(&mut self, dtr: Option<bool>, rts: Option<bool>) {
        if let Some(level) = dtr {
            self.dtr = Some(level);
        }
        if let Some(level) = rts {
            self.rts = Some(level);
        }
    }

    /// The interval the repeat timer waits for, clamped to
    /// [`MIN_REPEAT_MS`] and defaulting to [`DEFAULT_REPEAT_MS`] when the
    /// field holds no number.
    pub(super) fn repeat_interval_ms(&self, cx: &App) -> u64 {
        self.repeat_ms_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_REPEAT_MS)
            .max(MIN_REPEAT_MS)
    }

    /// The history entry ArrowUp steps to next, when there is one.
    pub(super) fn older_history(&self) -> Option<usize> {
        let next = self.history_index.map_or(0, |index| index + 1);
        (next < self.history.len()).then_some(next)
    }

    /// The history entry ArrowDown steps to next; `Some(None)` means the
    /// text being typed, `None` means the newest entry is already shown.
    pub(super) fn newer_history(&self) -> Option<Option<usize>> {
        let index = self.history_index?;
        Some(index.checked_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::SerialBarState;
    use tterm_core::events::ssh::SshConnectionProgressPayload;
    use tterm_core::serial::history::{SerialSend, SerialSendMode};

    fn progress(phase: &str) -> SshConnectionProgressPayload {
        SshConnectionProgressPayload::new(phase, phase)
    }

    fn send(id: &str) -> SerialSend {
        SerialSend {
            id: id.to_string(),
            connection_key: "port:COM3".to_string(),
            mode: SerialSendMode::Text,
            text: id.to_string(),
            sent_at: 0,
        }
    }

    #[test]
    fn a_reopened_port_unsets_the_line_levels() {
        let mut state = SerialBarState::new(1, true);
        state.set_level(Some(true), Some(false));
        assert_eq!((state.dtr, state.rts), (Some(true), Some(false)));

        assert!(state.sync_levels(2, None));
        assert_eq!(
            (state.dtr, state.rts),
            (None, None),
            "a new generation knows nothing about the old levels"
        );
    }

    #[test]
    fn new_connection_progress_unsets_the_line_levels_once() {
        let mut state = SerialBarState::new(1, true);
        assert!(state.sync_levels(1, Some(&progress("connecting"))));
        state.set_level(Some(true), None);

        assert!(
            !state.sync_levels(1, Some(&progress("connecting"))),
            "the same report leaves the levels alone"
        );
        assert_eq!(state.dtr, Some(true));
        assert!(state.sync_levels(1, Some(&progress("serial_waiting"))));
        assert_eq!(state.dtr, None);
    }

    #[test]
    fn the_arrows_walk_the_history_from_the_newest_send() {
        let mut state = SerialBarState::new(1, true);
        assert_eq!(
            state.older_history(),
            None,
            "an empty history recalls nothing"
        );
        state.history = vec![send("b"), send("a")];

        assert_eq!(state.older_history(), Some(0));
        state.history_index = Some(0);
        assert_eq!(state.older_history(), Some(1));
        state.history_index = Some(1);
        assert_eq!(state.older_history(), None, "the oldest send is the last");

        assert_eq!(state.newer_history(), Some(Some(0)));
        state.history_index = Some(0);
        assert_eq!(
            state.newer_history(),
            Some(None),
            "stepping past the newest send returns to the text being typed"
        );
        state.history_index = None;
        assert_eq!(state.newer_history(), None);
    }
}
