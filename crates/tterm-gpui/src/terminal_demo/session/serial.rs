//! What a serial session shows itself: arrival times, local echo and the line
//! the send bar sent.
//!
//! The port carries plain bytes, so the display work stays on this side of it:
//! the same `tterm-core` helpers the Tauri client uses (`LineTimestamper`,
//! `local_echo_text` and `sent_echo_line`) keep both clients showing the same
//! thing for the same device.

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, Local};
use tterm_core::serial::echo::{LineTimestamper, SentEcho, local_echo_text, sent_echo_line};

use crate::terminal_demo::binding::serial::SerialDisplayState;

/// The serial choices one generation of a session applies to its bytes.
///
/// It shares the tab's [`SerialDisplayState`], so a control-bar change reaches
/// a running session without reopening the port. The timestamper's position
/// belongs to the generation: a reconnect starts its output at a line start.
pub(super) struct SerialSessionDisplay {
    display: Arc<SerialDisplayState>,
    timestamper: Mutex<LineTimestamper>,
}

impl SerialSessionDisplay {
    /// The display a new generation reads its flags from.
    pub(super) fn new(display: Arc<SerialDisplayState>) -> Self {
        Self {
            display,
            timestamper: Mutex::new(LineTimestamper::default()),
        }
    }

    /// Whether output arriving now is stamped.
    pub(super) fn timestamps(&self) -> bool {
        self.display.timestamps()
    }

    /// Stamps each line that starts in `bytes`, when timestamps are on.
    ///
    /// Bytes that are not valid UTF-8 are decoded lossily, as the display
    /// shows them. The stamp is printable text, so the result is always valid
    /// UTF-8.
    pub(super) fn stamp_output(&self, bytes: &[u8]) -> Vec<u8> {
        self.stamp_output_at(bytes, &Local::now())
    }

    /// Stamps `bytes` with the given arrival time, for deterministic tests.
    pub(super) fn stamp_output_at(&self, bytes: &[u8], now: &DateTime<Local>) -> Vec<u8> {
        if !self.display.timestamps() {
            return bytes.to_vec();
        }
        let text = String::from_utf8_lossy(bytes);
        let stamped = self
            .timestamper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stamp(&text, now);
        stamped.into_bytes()
    }

    /// Starts the next output at a new line, after a line the window wrote.
    pub(super) fn start_timestamp_line(&self) {
        self.timestamper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .start_line();
    }

    /// What the display shows for typed text, when local echo is on.
    ///
    /// Escape sequences are the terminal's own replies, not text the user
    /// typed, so they are never echoed.
    pub(super) fn local_echo_bytes(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        if !self.display.local_echo() {
            return None;
        }
        let echoed = local_echo_text(&String::from_utf8_lossy(bytes));
        if echoed.is_empty() {
            return None;
        }
        Some(echoed.into_bytes())
    }

    /// The line the display shows for something the send bar sent.
    ///
    /// A line that starts mid-line is moved onto a line of its own first, and
    /// the line ends with a break, so the device's next output starts a fresh
    /// stamped line.
    pub(super) fn format_send_echo(
        &self,
        sent: SentEcho<'_>,
        cursor_col: usize,
        now: &DateTime<Local>,
    ) -> String {
        let stamp = self.display.timestamps().then_some(now);
        let line = sent_echo_line(sent, stamp);
        let prefix = if cursor_col > 0 { "\r\n" } else { "" };
        format!("{prefix}{line}\r\n")
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone, Timelike};
    use tterm_core::serial::SerialOptions;
    use tterm_core::serial::echo::{SentEcho, timestamp_prefix};
    use tterm_core::serial::settings::default_serial_options;

    use super::SerialSessionDisplay;
    use crate::terminal_demo::binding::serial::SerialDisplayState;

    fn now() -> chrono::DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 1, 1, 9, 5, 7)
            .single()
            .expect("local time")
            .with_nanosecond(42_000_000)
            .expect("nanoseconds")
    }

    fn serial_display(timestamps: bool, local_echo: bool) -> SerialSessionDisplay {
        let options = SerialOptions {
            timestamps,
            local_echo,
            ..default_serial_options()
        };
        SerialSessionDisplay::new(std::sync::Arc::new(SerialDisplayState::from_options(
            &options,
        )))
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).expect("the display is valid UTF-8")
    }

    #[test]
    fn output_is_untouched_when_timestamps_are_off() {
        let display = serial_display(false, false);
        assert_eq!(display.stamp_output_at(b"boot\r\n", &now()), b"boot\r\n");
    }

    #[test]
    fn each_output_line_is_stamped_once_across_chunks() {
        let display = serial_display(true, false);
        let stamp = timestamp_prefix(&now());
        assert_eq!(
            text(&display.stamp_output_at(b"boot", &now())),
            format!("{stamp}boot")
        );
        assert_eq!(
            text(&display.stamp_output_at(b"ing\r\nready\r\n", &now())),
            format!("ing\r\n{stamp}ready\r\n")
        );
        assert_eq!(
            text(&display.stamp_output_at(b"> ", &now())),
            format!("{stamp}> ")
        );
    }

    #[test]
    fn a_line_the_window_wrote_gets_the_next_stamp() {
        let display = serial_display(true, false);
        let stamp = timestamp_prefix(&now());
        display.stamp_output_at(b"partial", &now());
        display.start_timestamp_line();
        assert_eq!(
            text(&display.stamp_output_at(b"next", &now())),
            format!("{stamp}next")
        );
    }

    #[test]
    fn invalid_utf8_is_stamped_as_the_display_shows_it() {
        let display = serial_display(true, false);
        let stamp = timestamp_prefix(&now());
        let stamped = display.stamp_output_at(&[0xff, b'a'], &now());
        assert_eq!(
            text(&stamped),
            format!("{stamp}\u{fffd}a"),
            "lossy decoding keeps the bytes displayable"
        );
    }

    #[test]
    fn local_echo_is_off_until_the_bar_turns_it_on() {
        let display = serial_display(false, false);
        assert_eq!(display.local_echo_bytes(b"a\r"), None);

        let display = serial_display(false, true);
        assert_eq!(
            display.local_echo_bytes(b"ls\r").map(|bytes| text(&bytes)),
            Some("ls\r\n".to_string())
        );
        assert_eq!(
            display
                .local_echo_bytes(b"a\r\nb")
                .map(|bytes| text(&bytes)),
            Some("a\r\nb".to_string())
        );
        assert_eq!(
            display.local_echo_bytes(b"\x7f").map(|bytes| text(&bytes)),
            Some("\u{8} \u{8}".to_string())
        );
    }

    #[test]
    fn local_echo_hides_the_terminals_own_replies_and_empty_text() {
        let display = serial_display(false, true);
        assert_eq!(display.local_echo_bytes(b"\x1b[I"), None);
        assert_eq!(display.local_echo_bytes(b""), None);
    }

    #[test]
    fn a_sent_line_starts_a_new_line_only_mid_line() {
        let display = serial_display(false, false);
        let line = display.format_send_echo(SentEcho::Text("AT"), 0, &now());
        assert_eq!(line, "\x1b[36m→ AT\x1b[39m\r\n");

        let line = display.format_send_echo(SentEcho::Text("AT"), 3, &now());
        assert_eq!(line, "\r\n\x1b[36m→ AT\x1b[39m\r\n");
    }

    #[test]
    fn a_sent_line_carries_the_time_and_leaves_the_next_output_stamped() {
        let display = serial_display(true, true);
        let stamp = timestamp_prefix(&now());
        assert_eq!(
            display.format_send_echo(SentEcho::Bytes(&[0xaa, 0x05]), 0, &now()),
            format!("{stamp}\x1b[36m→ AA 05\x1b[39m\r\n")
        );
        display.start_timestamp_line();
        assert_eq!(
            text(&display.stamp_output_at(b"ok", &now())),
            format!("{stamp}ok"),
            "the device's answer starts one stamped line, not two"
        );
    }
}
