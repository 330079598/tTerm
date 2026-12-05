//! Tests for the one input path every terminal input takes.
//!
//! The encoding and pacing rules are checked directly, the observer and
//! interceptor order over a recording writer, and the wiring of a real live
//! session through [`TabBinding`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::workspace::tab_attention::TabAttentionStore;
use tterm_terminal::grid::{CellSize, GridSize};

use super::{
    INJECTION_CHUNK_BYTES, InjectionPayload, InjectionScope, InputPath, encode_injection,
    split_paced_chunks,
};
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
fn splitting_keeps_every_byte_in_order() {
    let payload: Vec<u8> = (0..10_000u32).map(|n| (n % 251) as u8).collect();
    let chunks = split_paced_chunks(&payload, INJECTION_CHUNK_BYTES);
    assert!(chunks.len() > 1);
    assert!(
        chunks
            .iter()
            .all(|chunk| !chunk.is_empty() && chunk.len() <= INJECTION_CHUNK_BYTES)
    );
    assert_eq!(chunks.concat(), payload);
}

#[test]
fn splitting_never_cuts_a_utf8_character() {
    let text = "终端é".repeat(1500);
    let bytes = text.as_bytes();
    let chunks = split_paced_chunks(bytes, 128);
    for chunk in &chunks {
        std::str::from_utf8(chunk).expect("each chunk is valid UTF-8");
    }
    assert_eq!(chunks.concat(), bytes);
}

#[test]
fn splitting_keeps_a_bracketed_paste_marker_whole() {
    let mut payload = vec![b'x'; INJECTION_CHUNK_BYTES - 4];
    payload.extend_from_slice(b"\x1b[200~");
    payload.extend_from_slice(&vec![b'y'; INJECTION_CHUNK_BYTES]);
    let chunks = split_paced_chunks(&payload, INJECTION_CHUNK_BYTES);
    assert_eq!(
        chunks
            .iter()
            .filter(|chunk| chunk.starts_with(b"\x1b[200~"))
            .count(),
        1,
        "the marker stays in one chunk"
    );
    assert!(chunks.iter().all(|chunk| !chunk.is_empty()));
    assert_eq!(chunks.concat(), payload);
}

#[test]
fn an_empty_payload_has_no_chunks() {
    assert!(split_paced_chunks(b"", INJECTION_CHUNK_BYTES).is_empty());
}

#[test]
fn a_limit_smaller_than_a_character_still_makes_progress() {
    assert_eq!(
        split_paced_chunks("é".as_bytes(), 1),
        vec![b"\xc3\xa9".as_slice()]
    );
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
fn a_large_payload_is_written_in_bounded_chunks_in_order() {
    let chunks = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&chunks);
    let path = InputPath::new(
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(move |bytes: &[u8]| {
            record.lock().expect("chunk log").push(bytes.to_vec());
            Ok(())
        }),
    );

    let payload = vec![b'a'; INJECTION_CHUNK_BYTES * 2 + 17];
    path.deliver(&payload, InjectionScope::Interactive)
        .expect("deliver");

    let chunks = chunks.lock().expect("chunk log");
    assert_eq!(chunks.len(), 3);
    assert!(
        chunks
            .iter()
            .all(|chunk| !chunk.is_empty() && chunk.len() <= INJECTION_CHUNK_BYTES)
    );
    assert_eq!(chunks.concat(), payload);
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
