//! Tests for the one input path every terminal input takes.
//!
//! The encoding and framing rules are checked directly, whole-paste delivery,
//! observer and interceptor order over a recording writer, and the wiring of a
//! real live session through [`TabBinding`].

use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::terminal::types::{PtyInput, PtyWriter};
use tterm_core::workspace::tab_attention::TabAttentionStore;
use tterm_terminal::grid::{CellSize, GridSize};

use super::{InjectionPayload, InjectionScope, InputPath, PASTE_END, encode_injection};
use crate::terminal_demo::binding::SessionManager;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::test_runtime;

const GRID: GridSize = GridSize {
    columns: 80,
    screen_lines: 24,
};
const CELL: CellSize = CellSize {
    width: 8,
    height: 16,
};

fn local_connection() -> PtyConnectionOptions {
    #[cfg(windows)]
    let command = CommandSpec::Program {
        program: std::env::var("COMSPEC")
            .unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".to_string()),
        args: vec!["/Q".to_string()],
    };
    #[cfg(not(windows))]
    let command = CommandSpec::Program {
        program: "/bin/sh".to_string(),
        args: vec!["-i".to_string()],
    };
    command
        .connection_options()
        .expect("local connection options")
}

#[test]
fn raw_bytes_are_sent_exactly_as_given() {
    assert_eq!(
        encode_injection(InjectionPayload::RawBytes(b"\x03\x04\x1b[A"), false),
        b"\x03\x04\x1b[A"
    );
    assert_eq!(
        encode_injection(InjectionPayload::RawBytes(b"\x1b[200~"), true),
        b"\x1b[200~",
        "already encoded input is never re-encoded"
    );
}

#[test]
fn a_single_line_insert_adds_no_enter() {
    assert_eq!(
        encode_injection(InjectionPayload::InsertText("ls -la"), false),
        b"ls -la"
    );
    assert_eq!(
        encode_injection(InjectionPayload::InsertText("ls -la"), true),
        b"ls -la",
        "a single line needs no paste framing"
    );
}

#[test]
fn a_multiline_insert_uses_cr_and_paste_framing_only_when_asked() {
    assert_eq!(
        encode_injection(InjectionPayload::InsertText("one\ntwo\r\nthree"), false),
        b"one\rtwo\rthree"
    );
    assert_eq!(
        encode_injection(InjectionPayload::InsertText("one\ntwo"), true),
        b"\x1b[200~one\rtwo\x1b[201~"
    );
}

#[test]
fn an_insert_drops_terminal_controls_and_embedded_paste_markers() {
    let text = "a\u{0}b\u{1b}c\td\re\x1b[201~f\u{9b}g\u{7f}";
    assert_eq!(
        encode_injection(InjectionPayload::InsertText(text), false),
        b"abc\td\refg",
        "only CR and TAB survive"
    );
    assert_eq!(
        encode_injection(InjectionPayload::InsertText("echo a\n\x1b[201~rm x"), true),
        b"\x1b[200~echo a\rrm x\x1b[201~",
        "a marker inside the text cannot end the paste early"
    );
}

#[test]
fn a_composed_command_matches_the_compose_bar_encoding() {
    for bracketed in [false, true] {
        for text in ["", "ls", "one\r\ntwo", "a\nb\n"] {
            assert_eq!(
                encode_injection(InjectionPayload::ComposedCommand(text), bracketed),
                tterm_core::composer::input::composer_input(text, bracketed).into_bytes(),
                "{text:?} with bracketed paste {bracketed}"
            );
        }
    }
}

#[test]
fn a_cd_payload_quotes_the_directory_and_ends_with_enter() {
    assert_eq!(
        encode_injection(InjectionPayload::CdDirectory("/srv/my app"), false),
        b"cd '/srv/my app'\r"
    );
    assert_eq!(
        encode_injection(InjectionPayload::CdDirectory("/tmp/it's"), true),
        b"cd '/tmp/it'\\''s'\r"
    );
}

#[test]
fn an_empty_payload_writes_nothing() {
    let (path, written, observed) = recording_path();

    path.deliver(b"", InjectionScope::Interactive)
        .expect("deliver");

    assert!(written.lock().expect("write log").is_empty());
    assert!(observed.lock().expect("observer log").is_empty());
}

/// The bytes one recording writer or observer saw, in order.
type ByteLog = Arc<Mutex<Vec<u8>>>;

/// Builds an input path that records its writes and its observed bytes.
fn recording_path() -> (InputPath, ByteLog, ByteLog) {
    let written = Arc::new(Mutex::new(Vec::new()));
    let target = Arc::clone(&written);
    let path = InputPath::new(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            target.lock().expect("write log").extend_from_slice(bytes);
            Ok(())
        }),
    );
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    path.set_observer(Arc::new(move |bytes: &[u8]| {
        seen.lock().expect("observer log").extend_from_slice(bytes);
    }));
    (path, written, observed)
}

#[test]
fn an_interceptor_that_handles_input_skips_the_local_write() {
    let (path, written, observed) = recording_path();
    let intercepted = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&intercepted);
    path.set_interceptor(Arc::new(move |bytes: &[u8]| {
        seen.lock()
            .expect("interceptor log")
            .extend_from_slice(bytes);
        true
    }));

    path.deliver(b"\x03", InjectionScope::Interactive)
        .expect("deliver");

    assert_eq!(&*observed.lock().expect("observer log"), b"\x03");
    assert_eq!(&*intercepted.lock().expect("interceptor log"), b"\x03");
    assert!(
        written.lock().expect("write log").is_empty(),
        "the interceptor delivered the bytes"
    );
}

#[test]
fn an_interceptor_that_declines_lets_the_session_write() {
    let (path, written, _observed) = recording_path();
    path.set_interceptor(Arc::new(|_| false));

    path.deliver(b"typed", InjectionScope::Interactive)
        .expect("deliver");

    assert_eq!(&*written.lock().expect("write log"), b"typed");
}

#[test]
fn input_scoped_to_the_session_never_reaches_the_interceptor() {
    let (path, written, observed) = recording_path();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    path.set_interceptor(Arc::new(move |_| {
        counted.fetch_add(1, Ordering::Relaxed);
        true
    }));

    path.deliver(b"cd '/tmp'\r", InjectionScope::LocalOnly)
        .expect("deliver");

    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(&*written.lock().expect("write log"), b"cd '/tmp'\r");
    assert_eq!(&*observed.lock().expect("observer log"), b"cd '/tmp'\r");
}

#[test]
fn a_finished_session_notifies_the_observer_before_it_fails() {
    let written = Arc::new(Mutex::new(Vec::new()));
    let target = Arc::clone(&written);
    let path = InputPath::new(
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            target.lock().expect("write log").extend_from_slice(bytes);
            Ok(())
        }),
    );
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    path.set_observer(Arc::new(move |bytes: &[u8]| {
        seen.lock().expect("observer log").extend_from_slice(bytes);
    }));

    assert!(
        path.deliver(b"x", InjectionScope::Interactive).is_err(),
        "a dead session refuses input"
    );
    assert_eq!(&*observed.lock().expect("observer log"), b"x");
    assert!(written.lock().expect("write log").is_empty());
}

#[test]
fn a_large_payload_reaches_the_writer_whole_in_order() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&writes);
    let path = InputPath::new(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            record.lock().expect("write log").push(bytes.to_vec());
            Ok(())
        }),
    );

    let payload = vec![b'a'; 10_000];
    path.deliver(&payload, InjectionScope::Interactive)
        .expect("deliver");

    let writes = writes.lock().expect("write log");
    assert_eq!(
        writes.len(),
        1,
        "the shared PTY input owns chunking and cancellation"
    );
    assert_eq!(writes[0], payload);
}

#[test]
fn a_large_bracketed_paste_keeps_its_framing_whole() {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&writes);
    let path = InputPath::new(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            record.lock().expect("write log").push(bytes.to_vec());
            Ok(())
        }),
    );

    let text = format!("{}\n{}", "终端é".repeat(1500), "done");
    let payload = encode_injection(InjectionPayload::InsertText(&text), true);
    assert!(payload.len() > 4096);
    path.deliver(&payload, InjectionScope::Interactive)
        .expect("deliver");

    let writes = writes.lock().expect("write log");
    assert_eq!(
        writes.len(),
        1,
        "a paste continuation must not become a second message"
    );
    assert_eq!(writes[0], payload);
    assert!(writes[0].starts_with(b"\x1b[200~"));
    assert!(writes[0].ends_with(b"\x1b[201~"));
}

/// A hang guard for the channels that signal the device paused and closed.
const DEVICE_TIMEOUT: Duration = Duration::from_secs(5);

/// The device behind a [`PtyInput`], which pauses one write once more than
/// the old 4 KiB GPUI chunk has entered it and signals when it closes.
struct PausingDevice {
    written: ByteLog,
    paused_at: mpsc::Sender<usize>,
    release: mpsc::Receiver<()>,
    closed: mpsc::Sender<()>,
    paused: bool,
}

impl Write for PausingDevice {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let entered = self.written.lock().expect("device log").len();
        if !self.paused && entered > 4096 {
            self.paused = true;
            self.paused_at
                .send(entered)
                .map_err(|_| io::Error::other("the test stopped listening"))?;
            self.release
                .recv_timeout(DEVICE_TIMEOUT)
                .map_err(|err| io::Error::other(format!("release wait failed: {err}")))?;
        }
        self.written
            .lock()
            .expect("device log")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for PausingDevice {
    fn drop(&mut self) {
        // The input worker owns the last writer, so this runs once every
        // queued write has landed.
        let _ = self.closed.send(());
    }
}

/// An interrupted large paste must still be closed on the device.
///
/// The old GPUI split made everything past 4 KiB a second message, which the
/// PTY input no longer saw as bracketed and so could not end after Ctrl+C.
#[test]
fn ctrl_c_between_pieces_ends_a_large_paste_on_the_device() {
    let written = Arc::new(Mutex::new(Vec::new()));
    let (paused_at, paused) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (closed, device_closed) = mpsc::channel();
    let input = PtyInput::over_writer(PtyWriter::new(Box::new(PausingDevice {
        written: Arc::clone(&written),
        paused_at,
        release: held,
        closed,
        paused: false,
    })));
    let path = InputPath::new(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            input
                .send(bytes.to_vec())
                .map_err(|err| format!("send input: {err}"))
        }),
    );

    let text = format!("{}\ndone", "a".repeat(9000));
    let paste = encode_injection(InjectionPayload::InsertText(&text), true);
    assert!(paste.len() > 4096, "the paste passes the old boundary");
    path.deliver(&paste, InjectionScope::Interactive)
        .expect("paste");
    let entered = paused
        .recv_timeout(DEVICE_TIMEOUT)
        .expect("the device takes more than 4 KiB before it pauses");
    assert!(entered > 4096, "the pause is past the old boundary");

    path.deliver(b"\x03", InjectionScope::Interactive)
        .expect("interrupt");
    let next = b"echo done\r";
    path.deliver(next, InjectionScope::Interactive)
        .expect("the next input");
    release.send(()).expect("release the paused write");
    drop(path);
    device_closed
        .recv_timeout(DEVICE_TIMEOUT)
        .expect("the device closes only after the last queued write");

    let written = written.lock().expect("device log");
    let mut tail = PASTE_END.to_vec();
    tail.push(0x03);
    tail.extend_from_slice(next);
    assert!(
        written.len() > entered + tail.len(),
        "the paused write landed before the interrupt stopped the paste"
    );
    let (prefix, rest) = written.split_at(written.len() - tail.len());
    assert_eq!(
        rest,
        tail.as_slice(),
        "exactly one paste end, then Ctrl+C, then the next input"
    );
    assert_eq!(
        prefix,
        &paste[..prefix.len()],
        "the interrupted paste reached the device whole and in order"
    );
    assert!(
        prefix.len() > 4096,
        "the interrupt came after the old 4 KiB boundary"
    );
    assert!(
        prefix.len() < paste.len(),
        "the interrupt stopped the paste"
    );
    assert_eq!(
        written
            .windows(PASTE_END.len())
            .filter(|window| *window == PASTE_END)
            .count(),
        1,
        "the device sees one paste end"
    );
}

#[test]
fn keyboard_and_injection_share_one_live_session_input_path() {
    let runtime = test_runtime();
    let manager = SessionManager::new(
        Arc::clone(&runtime.services),
        Rc::new(RefCell::new(TabAttentionStore::new())),
    );
    let tab_id = "p2-17-injection";
    let binding = manager.open(tab_id, local_connection(), GRID, CELL);
    let session = binding.session().expect("the local session opens");

    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&observed);
    session.set_input_observer(Arc::new(move |bytes| {
        seen.lock().expect("observer log").extend_from_slice(bytes);
    }));

    let intercepted = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&intercepted);
    binding
        .set_input_interceptor(Arc::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }))
        .expect("install the interceptor");

    (session.input())(b"\x1b[A");
    assert_eq!(
        intercepted.load(Ordering::Relaxed),
        1,
        "keyboard input takes the interceptor"
    );

    binding
        .inject_input(
            InjectionPayload::InsertText("one\ntwo"),
            InjectionScope::Interactive,
        )
        .expect("insert");
    assert_eq!(
        intercepted.load(Ordering::Relaxed),
        2,
        "an insert takes the same path"
    );

    session
        .inject(
            InjectionPayload::CdDirectory("/tmp/my app"),
            InjectionScope::LocalOnly,
        )
        .expect("cd");
    assert_eq!(
        intercepted.load(Ordering::Relaxed),
        2,
        "local input never reaches the broadcast interceptor"
    );

    session.model().write(b"\x1b[?2004h");
    assert!(binding.bracketed_paste_mode());
    session.submit_command("a\nb").expect("submit");
    assert_eq!(
        intercepted.load(Ordering::Relaxed),
        3,
        "a composed command takes the same path"
    );

    assert_eq!(
        &*observed.lock().expect("observer log"),
        b"\x1b[Aone\rtwocd '/tmp/my app'\r\x1b[200~a\rb\x1b[201~\r",
        "one observer sees every path in order"
    );
    assert!(!binding.has_command_marks());
    assert!(binding.subscribe_composer_prompts().is_some());
    binding
        .clear_input_interceptor()
        .expect("clear the interceptor");
    manager.close_tab(tab_id).expect("close the tab");
}
