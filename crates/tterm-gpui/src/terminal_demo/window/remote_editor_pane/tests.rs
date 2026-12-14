//! The format rules the remote editor saves by, and the unsaved marker the
//! normalized text produces.

use super::format::{DocumentFormat, LineEnding, UniformLineEnding};
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, RemoteFileEditState};

/// Reads `raw` as the editor does and returns the format with the text the
/// tab would show.
fn open(raw: &str) -> (DocumentFormat, String) {
    DocumentFormat::decode(raw)
}

/// The editor state a load of `raw` leaves, the way the pane builds it: the
/// file's text is normalized before it reaches the state.
fn loaded_state(raw: &str) -> (DocumentFormat, RemoteFileEditState) {
    let (format, normalized) = open(raw);
    let mut state =
        RemoteFileEditState::loading("/srv/file.txt".to_owned(), "file.txt".to_owned(), false);
    state.apply_loaded_file(LoadedRemoteFile {
        path: "/srv/file.txt".to_owned(),
        file_name: "file.txt".to_owned(),
        content: normalized,
        modified_at: Some(1),
        size: raw.len() as u64,
    });
    (format, state)
}

#[test]
fn an_lf_file_round_trips_untouched_and_edited() {
    let raw = "one\ntwo\n";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert!(!format.has_bom);
    assert_eq!(normalized, raw);
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(
        format.encode("one\nchanged\nthree\n"),
        "one\nchanged\nthree\n"
    );
}

#[test]
fn a_crlf_file_keeps_its_carriage_returns_across_a_save() {
    let raw = "one\r\ntwo\r\n";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Crlf);
    assert_eq!(normalized, "one\ntwo\n");
    assert_eq!(format.encode(&normalized), raw);
    // A line the user adds takes the file's ending rather than the editor's.
    assert_eq!(
        format.encode("one\ntwo\nthree\n"),
        "one\r\ntwo\r\nthree\r\n"
    );
}

#[test]
fn a_cr_file_keeps_its_lone_carriage_returns_across_a_save() {
    let raw = "one\rtwo\r";
    let (format, normalized) = open(raw);
    assert_eq!(format.line_ending, LineEnding::Cr);
    assert_eq!(normalized, "one\ntwo\n");
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(format.encode("one\ntwo\nthree\n"), "one\rtwo\rthree\r");
}

#[test]
fn a_file_without_a_line_break_stays_lf() {
    let (format, normalized) = open("one line");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(normalized, "one line");
    let (format, normalized) = open("");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(normalized, "");
    assert_eq!(format.encode(&normalized), "");
}

#[test]
fn a_bom_is_hidden_from_the_editor_and_put_back_on_save() {
    for (raw, written) in [
        ("\u{feff}one\ntwo\n", "\u{feff}one\nchanged\n"),
        ("\u{feff}one\r\ntwo\r\n", "\u{feff}one\r\nchanged\r\n"),
        ("\u{feff}one\rtwo\r", "\u{feff}one\rchanged\r"),
    ] {
        let (format, normalized) = open(raw);
        assert!(format.has_bom, "{raw:?} starts with a byte-order mark");
        assert!(
            !normalized.starts_with('\u{feff}'),
            "the editor never shows the mark"
        );
        assert_eq!(format.encode(&normalized), raw);
        let edited = format.encode("one\nchanged\n");
        assert_eq!(edited, written, "an edit keeps the mark and the ending");
        assert!(edited.starts_with('\u{feff}'));
    }
}

#[test]
fn an_empty_file_with_a_bom_keeps_it() {
    let (format, normalized) = open("\u{feff}");
    assert!(format.has_bom);
    assert_eq!(normalized, "");
    assert_eq!(format.line_ending, LineEnding::Lf);
    assert_eq!(format.encode(&normalized), "\u{feff}");
    assert_eq!(format.encode("new\n"), "\u{feff}new\n");
}

#[test]
fn mixed_line_endings_round_trip_byte_for_byte_when_untouched() {
    let raw = "a\r\nb\nc\r\n";
    let (format, normalized) = open(raw);
    assert_eq!(
        format.line_ending,
        LineEnding::Mixed {
            fallback: UniformLineEnding::Crlf,
        }
    );
    assert_eq!(normalized, "a\nb\nc\n");
    assert_eq!(format.encode(&normalized), raw);
}

#[test]
fn an_edited_mixed_file_is_written_with_one_ending() {
    let raw = "a\r\nb\nc\r\n";
    let (format, _) = open(raw);
    assert_eq!(
        format.encode("a\nb\nc\nd\n"),
        "a\r\nb\r\nc\r\nd\r\n",
        "the fallback is the ending the file used most"
    );
}

#[test]
fn a_mixed_file_with_a_bom_keeps_it_and_falls_back_to_lf_on_a_tie() {
    let raw = "\u{feff}a\r\nb\rc\n";
    let (format, normalized) = open(raw);
    assert!(format.has_bom);
    assert_eq!(
        format.line_ending,
        LineEnding::Mixed {
            fallback: UniformLineEnding::Lf,
        },
        "a tie goes to the editor's own ending"
    );
    assert_eq!(normalized, "a\nb\nc\n");
    assert_eq!(format.encode(&normalized), raw);
    assert_eq!(format.encode("a\nb\nc\nd\n"), "\u{feff}a\nb\nc\nd\n");
}

#[test]
fn a_saved_mixed_file_is_now_the_file_on_the_server() {
    let raw = "a\r\nb\nc\r\n";
    let (mut format, _) = open(raw);
    let sent_normalized = "a\nb\nc\nd\n".to_owned();
    let sent_raw = format.encode(&sent_normalized);
    assert_eq!(sent_raw, "a\r\nb\r\nc\r\nd\r\n");
    format.mark_saved(&sent_normalized, &sent_raw);
    assert_eq!(format.line_ending, LineEnding::Crlf);
    assert_eq!(format.encode(&sent_normalized), sent_raw);
    assert_eq!(format.encode("a\nb\n"), "a\r\nb\r\n");
}

#[test]
fn a_crlf_file_with_a_bom_loads_clean_and_turns_dirty_only_on_an_edit() {
    let (format, mut state) = loaded_state("\u{feff}one\r\ntwo\r\n");
    assert!(!state.is_dirty(), "the normalized text matches the file");
    assert_eq!(state.content, "one\ntwo\n");
    state.set_content("one\ntwo\nthree\n".to_owned());
    assert!(state.is_dirty());
    assert_eq!(
        format.encode(&state.content),
        "\u{feff}one\r\ntwo\r\nthree\r\n"
    );
    state.set_content("one\ntwo\n".to_owned());
    assert!(!state.is_dirty(), "reverting to the loaded text is clean");
}

#[test]
fn a_mixed_file_loads_clean_and_saves_its_own_bytes_until_it_is_edited() {
    let raw = "\u{feff}a\r\nb\nc\r";
    let (format, mut state) = loaded_state(raw);
    assert!(!state.is_dirty());
    assert_eq!(format.encode(&state.content), raw);
    state.set_content("a\nb\nc\nd\n".to_owned());
    assert!(state.is_dirty());
    assert_eq!(format.encode(&state.content), "\u{feff}a\nb\nc\nd\n");
    state.set_content("a\nb\nc\n".to_owned());
    assert!(!state.is_dirty());
    assert_eq!(format.encode(&state.content), raw);
}
