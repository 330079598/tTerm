//! Behaviour tests for the terminal model.
//!
//! They drive the public API the session layer and the view use: writing
//! session output, taking frames, consuming intents, selecting and searching.
//! The last tests are the crash tests P0-09 requires: a hand-written boundary
//! corpus, an overlong-sequence test, and a seeded random stream of a hundred
//! thousand input groups.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use alacritty_terminal::term::TermMode;

use crate::color::{Color, NamedColor, Rgb};
use crate::event::{Clipboard, Intent};
use crate::grid::{CellSize, GridPoint, GridRange, GridSize};
use crate::mode::Modes;
use crate::search::{Search, SearchDirection};
use crate::selection::{SelectionKind, SelectionRange, Side};
use crate::snapshot::{CursorShape, Snapshot};
use crate::terminal::{ClipboardPolicy, Config, Scroll, Terminal};

const CELL: CellSize = CellSize::new(8, 16);

fn terminal(columns: usize, lines: usize, scrollback: usize) -> Terminal {
    Terminal::new(
        Config {
            scrollback,
            ..Config::default()
        },
        GridSize::new(columns, lines),
        CELL,
    )
}

fn row_text(frame: &Snapshot, line: usize) -> String {
    frame
        .row(line)
        .map(|row| row.cells().iter().map(|cell| cell.ch).collect())
        .unwrap_or_default()
}

fn trimmed_row_text(frame: &Snapshot, line: usize) -> String {
    row_text(frame, line).trim_end().to_string()
}

fn screen_text(frame: &Snapshot) -> Vec<String> {
    (0..frame.line_count())
        .map(|line| row_text(frame, line))
        .collect()
}

fn write_replies(intents: Vec<Intent>) -> Vec<Vec<u8>> {
    intents
        .into_iter()
        .filter_map(|intent| match intent {
            Intent::WriteToPty(bytes) => Some(bytes),
            _ => None,
        })
        .collect()
}

fn damaged_lines(frame: &Snapshot) -> Vec<(usize, usize, usize)> {
    frame
        .damage()
        .rows()
        .iter()
        .map(|line| (line.line, line.left, line.right))
        .collect()
}

// ---------------------------------------------------------------------------
// Writing output and reading it back
// ---------------------------------------------------------------------------

#[test]
fn first_frame_contains_the_visible_grid_and_its_defaults() {
    let terminal = terminal(20, 5, 0);
    let frame = terminal.snapshot();

    assert_eq!(frame.version(), 1);
    assert_eq!(frame.grid(), GridSize::new(20, 5));
    assert_eq!(frame.cell_size(), CELL);
    assert_eq!(frame.line_count(), 5);
    assert_eq!(frame.cell_count(), 20 * 5);
    assert_eq!(frame.history_size(), 0);
    assert_eq!(frame.display_offset(), 0);
    assert!(!frame.is_scrolled_back());
    assert!(frame.damage().is_full(), "a new terminal is fully damaged");
    assert_eq!(frame.cursor().point, GridPoint::new(0, 0));
    assert_eq!(frame.cursor().shape, CursorShape::Block);
    assert!(frame.cursor().is_visible());
    assert!(frame.modes().contains(Modes::SHOW_CURSOR));
    assert!(frame.modes().contains(Modes::LINE_WRAP));
    assert!(!frame.bottom_line_occupied());
}

#[test]
fn synchronized_output_is_reported_while_the_parser_holds_it() {
    let model = terminal(20, 5, 0);
    assert!(!model.has_synchronized_output());

    // The mode is open after BSU, but there is nothing buffered to order yet.
    model.write(b"\x1b[?2026h");
    assert!(!model.has_synchronized_output());

    model.write(b"HELD\x1b[4;7H");
    assert!(model.has_synchronized_output());
    assert!(!screen_text(&model.snapshot())[0].contains("HELD"));

    model.write(b"\x1b[?2026l");
    assert!(!model.has_synchronized_output());
    assert!(screen_text(&model.snapshot())[0].contains("HELD"));

    // A mode set that includes 2026 starts the update just as the exact form
    // does, so the session must ask the parser instead of parsing this itself.
    let model = terminal(20, 5, 0);
    model.write(b"\x1b[?2004;2026hX");
    assert!(model.has_synchronized_output());
}

#[test]
fn an_unclosed_synchronized_update_expires_with_its_buffered_replies() {
    let model = terminal(20, 5, 0);
    model.write(b"\x1b[?2026hHELD\x1b[4;7H\x1b[6n");
    let deadline = model
        .synchronized_output_deadline()
        .expect("BSU records an abort deadline");
    assert!(model.has_synchronized_output());
    assert!(!screen_text(&model.snapshot())[0].contains("HELD"));

    assert!(
        !model.flush_synchronized_output_at(deadline - Duration::from_millis(1)),
        "a block inside its deadline stays buffered"
    );
    assert!(!screen_text(&model.snapshot())[0].contains("HELD"));

    assert!(
        model.flush_synchronized_output_at(deadline),
        "the expired block is aborted"
    );
    assert!(!model.has_synchronized_output());
    assert!(model.synchronized_output_deadline().is_none());
    assert!(screen_text(&model.snapshot())[0].contains("HELD"));
    assert_eq!(
        write_replies(model.drain_intents()),
        vec![b"\x1b[4;7R".to_vec()],
        "the buffered query is answered at its stream position"
    );
}

#[test]
fn an_empty_synchronized_update_expires_before_the_next_output() {
    let model = terminal(20, 5, 0);
    model.write(b"\x1b[?2026h");
    assert!(
        !model.has_synchronized_output(),
        "no bytes are buffered yet"
    );
    let deadline = model
        .synchronized_output_deadline()
        .expect("BSU records an abort deadline even with an empty buffer");

    model.write(b"LATER");
    assert_eq!(
        trimmed_row_text(&model.snapshot(), 0),
        "",
        "output after an open BSU is still held for the update"
    );

    assert!(model.flush_synchronized_output_at(deadline));
    model.write(b"NOW");
    assert_eq!(
        trimmed_row_text(&model.snapshot(), 0),
        "LATERNOW",
        "the buffer and the following output are applied in stream order"
    );
}

#[test]
fn mode_sets_combine_for_groups() {
    let combined = Modes::APP_CURSOR.union(Modes::APP_KEYPAD);
    assert!(combined.contains(Modes::APP_CURSOR));
    assert!(combined.contains(Modes::APP_KEYPAD));
    assert_eq!(
        combined.bits(),
        Modes::APP_CURSOR.bits() | Modes::APP_KEYPAD.bits()
    );
}

#[test]
fn mouse_motion_modes_map_to_alacritty_flags() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"\x1b[?1002h");
    let frame = terminal.snapshot();
    assert!(frame.modes().contains(Modes::MOUSE_DRAG));
    assert!(!frame.modes().contains(Modes::MOUSE_MOTION));

    terminal.write(b"\x1b[?1003h");
    let frame = terminal.snapshot();
    assert!(frame.modes().contains(Modes::MOUSE_MOTION));
    assert!(!frame.modes().contains(Modes::MOUSE_DRAG));
}

#[test]
fn writes_text_and_places_the_cursor() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"hello");
    let frame = terminal.snapshot();

    assert_eq!(trimmed_row_text(&frame, 0), "hello");
    assert_eq!(frame.cursor().point, GridPoint::new(0, 5));
    assert_eq!(frame.cursor().cell.as_ref().map(|cell| cell.ch), Some(' '));
}

#[test]
fn a_utf8_sequence_split_across_writes_survives() {
    let terminal = terminal(10, 3, 0);
    // "中" is E4 B8 AD; the session reader may hand it over in three pieces.
    terminal.write(b"\xe4");
    terminal.write(b"\xb8");
    terminal.write(b"\xad");
    let frame = terminal.snapshot();

    assert_eq!(
        frame.row(0).and_then(|row| row.cell(0)).map(|cell| cell.ch),
        Some('中')
    );
    assert!(
        frame
            .row(0)
            .is_some_and(|row| row.cell(0).is_some_and(|cell| cell.attributes.wide))
    );
    assert!(
        frame
            .row(0)
            .is_some_and(|row| row.cell(1).is_some_and(|cell| cell.attributes.wide_spacer))
    );
}

#[test]
fn invalid_utf8_becomes_replacement_characters_instead_of_panicking() {
    let terminal = terminal(10, 3, 0);
    terminal.write(b"a\xff\xfe\xef\xbcb");
    let frame = terminal.snapshot();

    let text = trimmed_row_text(&frame, 0);
    assert!(text.starts_with('a'), "{text:?}");
    assert!(text.ends_with('b'), "{text:?}");
    assert!(
        text.contains('\u{fffd}'),
        "invalid bytes become replacement characters: {text:?}"
    );
}

#[test]
fn combining_marks_stay_on_their_cell() {
    let terminal = terminal(10, 3, 0);
    terminal.write("e\u{0301}x".as_bytes());
    let frame = terminal.snapshot();

    let first = frame
        .row(0)
        .and_then(|row| row.cell(0))
        .expect("first cell");
    assert_eq!(first.ch, 'e');
    assert_eq!(first.zerowidth.as_deref(), Some(&['\u{0301}'][..]));
    assert_eq!(
        frame.row(0).and_then(|row| row.cell(1)).map(|cell| cell.ch),
        Some('x')
    );
}

#[test]
fn colors_keep_the_semantic_form_the_application_asked_for() {
    let terminal = terminal(40, 3, 0);
    terminal.write(b"\x1b[31mred\x1b[0m \x1b[38;5;200mpal\x1b[0m \x1b[38;2;1;2;3mtrue\r\n");
    let frame = terminal.snapshot();
    let row = frame.row(0).expect("first row");

    assert_eq!(
        row.cell(0).map(|cell| cell.foreground),
        Some(Color::Named(NamedColor::Red))
    );
    assert_eq!(row.cell(0).map(|cell| cell.ch), Some('r'));
    assert_eq!(
        row.cell(3).map(|cell| cell.foreground),
        Some(Color::Named(NamedColor::Foreground))
    );
    assert_eq!(
        row.cell(4).map(|cell| cell.foreground),
        Some(Color::Indexed(200))
    );
    assert_eq!(row.cell(4).map(|cell| cell.ch), Some('p'));
    assert_eq!(
        row.cell(8).map(|cell| cell.foreground),
        Some(Color::Spec(Rgb { r: 1, g: 2, b: 3 }))
    );
    assert_eq!(row.cell(8).map(|cell| cell.ch), Some('t'));
}

#[test]
fn attributes_and_hyperlinks_are_copied() {
    let terminal = terminal(40, 3, 0);
    terminal.write(b"\x1b[1;4;58;5;9mstyle\x1b[0m");
    terminal.write(b"\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\");
    let frame = terminal.snapshot();
    let row = frame.row(0).expect("first row");

    let styled = row.cell(0).expect("styled cell");
    assert!(styled.attributes.bold);
    assert_eq!(styled.attributes.underline, crate::cell::Underline::Single);
    assert_eq!(styled.underline_color, Some(Color::Indexed(9)));

    let linked = row.cell(5).expect("linked cell");
    let link = linked.hyperlink.as_ref().expect("hyperlink");
    assert_eq!(link.uri(), "https://example.com");
    assert!(
        link.id().ends_with("_alacritty"),
        "generated id: {}",
        link.id()
    );
}

#[test]
fn state_stays_consistent_after_an_alternate_screen_switch() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"main");
    let before = terminal.snapshot();
    assert_eq!(trimmed_row_text(&before, 0), "main");

    terminal.write(b"\x1b[?1049h");
    let alternate = terminal.snapshot();
    assert!(alternate.modes().contains(Modes::ALT_SCREEN));
    assert!(
        alternate.damage().is_full(),
        "switching screens changes everything"
    );
    assert_eq!(trimmed_row_text(&alternate, 0), "");

    terminal.write(b"\x1b[?1049l");
    let primary = terminal.snapshot();
    assert!(!primary.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(trimmed_row_text(&primary, 0), "main");
}

// ---------------------------------------------------------------------------
// Damage tracking
// ---------------------------------------------------------------------------

#[test]
fn output_that_scrolls_the_screen_is_fully_damaged() {
    let terminal = terminal(20, 5, 100);
    terminal.snapshot();

    // Put the cursor on the last line and let one line feed rotate the screen.
    terminal.write(b"\x1b[5;1H\r\n");
    let scrolled = terminal.snapshot();
    assert!(
        scrolled.damage().is_full(),
        "each screen scroll damages everything"
    );

    // A flood of lines scrolls on almost every byte, so again everything.
    terminal.write(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n");
    assert!(terminal.snapshot().damage().is_full());
}

#[test]
fn output_while_scrolled_back_is_fully_damaged() {
    let terminal = terminal(20, 4, 100);
    for index in 0..10 {
        terminal.write(format!("line {index}\r\n").as_bytes());
    }
    terminal.scroll(Scroll::Delta(3));
    let reading = terminal.snapshot();
    assert_eq!(reading.display_offset(), 3);
    assert!(!reading.is_scrolled_to_top());

    terminal.write(b"\r\n");
    let after = terminal.snapshot();

    assert!(
        after.damage().is_full(),
        "the viewport moved, so no row keeps its content"
    );
    assert_eq!(
        after.display_offset(),
        4,
        "the display offset grows so the user keeps reading the same history"
    );
    assert!(after.is_scrolled_back());
}

#[test]
fn scrollback_eviction_advances_generation_without_approximate_counts() {
    let terminal = terminal(20, 4, 5);
    terminal.write(b"L00\r\nL01\r\nL02\r\nL03\r\n");
    let before = terminal.snapshot();
    let before_generation = before.scrollback_generation();

    terminal.scroll(Scroll::Delta(2));
    terminal.write(b"L04\r\nL05\r\nL06\r\nL07\r\nL08\r\nL09\r\n");
    let first_eviction = terminal.snapshot();
    assert!(first_eviction.scrollback_generation() > before_generation);
    assert_eq!(trimmed_row_text(&first_eviction, 0), "L02");

    terminal.write(b"L10\r\nL11\r\nL12\r\n");
    let second_eviction = terminal.snapshot();
    assert!(second_eviction.scrollback_generation() > first_eviction.scrollback_generation());
    assert_eq!(trimmed_row_text(&second_eviction, 0), "L05");
}

#[test]
fn long_wrapped_line_evicts_history_without_a_newline() {
    let terminal = terminal(4, 2, 2);
    terminal.write(b"old-0\r\nold-1\r\n");
    let before = terminal.snapshot();
    terminal.scroll(Scroll::Top);
    terminal.snapshot();

    terminal.write(b"abcdefghijklmno");
    let after = terminal.snapshot();
    assert!(after.scrollback_generation() > before.scrollback_generation());
    assert!(after.history_size() <= 2);
    assert!(
        after
            .rows()
            .iter()
            .any(|row| { row.cells().iter().any(|cell| cell.ch != ' ') })
    );
}

#[test]
fn evicting_then_entering_the_alternate_screen_in_one_write_advances_the_generation() {
    let terminal = terminal(20, 3, 2);
    terminal.write(b"old-0\r\nold-1\r\nold-2\r\nold-3\r\nold-4\r\n");
    let before = terminal.snapshot();
    terminal.write(b"new-0\r\nnew-1\r\n\x1b[?1049h");
    let after = terminal.snapshot();
    assert!(after.modes().contains(crate::mode::Modes::ALT_SCREEN));
    assert!(after.scrollback_generation() > before.scrollback_generation());
}

#[test]
fn csi_scroll_up_and_index_evict_history() {
    for sequence in [b"\x1b[3S".as_slice(), b"\x1bD".as_slice()] {
        let terminal = terminal(20, 3, 2);
        terminal.write(b"old-0\r\nold-1\r\nold-2\r\n");
        let before = terminal.snapshot();
        terminal.write(sequence);
        let after = terminal.snapshot();
        assert!(
            after.scrollback_generation() > before.scrollback_generation(),
            "sequence {sequence:?} must advance the generation when history is full"
        );
    }
}

#[test]
fn middle_linefeed_and_partial_scroll_region_do_not_mix_view_content() {
    let terminal = terminal(12, 5, 4);
    terminal.write(b"seed-0\r\nseed-1\r\nseed-2\r\nseed-3\r\n");
    let before = terminal.snapshot();

    terminal.write(b"\x1b[3;1H\r\n");
    let middle = terminal.snapshot();
    assert!(middle.rows().iter().all(|row| !row.cells().is_empty()));

    terminal.write(b"\x1b[2;4r\x1b[4;1H\r\n\x1b[r");
    let region = terminal.snapshot();
    assert!(region.rows().iter().all(|row| !row.cells().is_empty()));
    assert!(region.scrollback_generation() >= before.scrollback_generation());
}

#[test]
fn clearing_history_then_output_starts_a_consistent_generation() {
    let terminal = terminal(12, 4, 3);
    terminal.write(b"old-0\r\nold-1\r\nold-2\r\nold-3\r\n");
    terminal.scroll(Scroll::Top);
    let before = terminal.snapshot();
    terminal.write(b"\x1b[3J");
    let cleared = terminal.snapshot();
    assert_eq!(cleared.history_size(), 0);
    assert_eq!(cleared.display_offset(), 0);
    assert!(
        cleared.scrollback_generation() > before.scrollback_generation(),
        "clearing the history moves every absolute line"
    );
    terminal.write(b"fresh\r\n");
    let after = terminal.snapshot();
    assert!(after.history_size() <= 1);
    assert!(after.rows().iter().all(|row| !row.cells().is_empty()));
    assert!(
        screen_text(&after)
            .iter()
            .any(|line| line.trim_end() == "fresh"),
        "output after the clear starts a new history: {}",
        after.history_size()
    );
}

#[test]
fn clear_and_fresh_output_in_one_write_replaces_the_history() {
    let terminal = terminal(20, 4, 6);
    terminal.write(b"old-0\r\nold-1\r\nold-2\r\nold-3\r\nold-4\r\nold-5\r\n");
    let before = terminal.snapshot();
    assert!(before.history_size() > 0);

    let mut bytes = b"\x1b[H\x1b[2J\x1b[3J".to_vec();
    for index in 0..12 {
        bytes.extend_from_slice(format!("fresh-{index}\r\n").as_bytes());
    }
    terminal.write(&bytes);
    let after = terminal.snapshot();
    assert!(
        after.scrollback_generation() > before.scrollback_generation(),
        "the clear is visible even though fresh output follows in the same write"
    );
    assert!(after.history_size() <= 6);
    assert!(
        screen_text(&after)
            .iter()
            .any(|line| line.contains("fresh-11")),
        "the fresh output is visible"
    );
    assert!(
        screen_text(&after)
            .iter()
            .all(|line| !line.contains("old-")),
        "no old line survives the clear"
    );
}

#[test]
fn clearing_the_viewport_keeps_the_main_history() {
    let terminal = terminal(20, 4, 4);
    terminal.write(b"old-0\r\nold-1\r\nold-2\r\nold-3\r\nold-4\r\nold-5\r\n");
    let before = terminal.snapshot();
    assert!(before.history_size() > 0);
    terminal.write(b"\x1b[2J");
    let cleared = terminal.snapshot();
    assert!(
        cleared.history_size() >= before.history_size() && cleared.history_size() > 0,
        "ED 2 clears the viewport, not the scrollback: {} -> {}",
        before.history_size(),
        cleared.history_size()
    );
    assert!(
        cleared
            .rows()
            .iter()
            .all(|row| row.cells().iter().all(|cell| cell.ch == ' ')),
        "the viewport itself is blank"
    );
}

#[test]
fn clearing_the_alternate_screen_keeps_the_main_history() {
    let terminal = terminal(20, 4, 4);
    terminal.write(b"old-0\r\nold-1\r\nold-2\r\nold-3\r\nold-4\r\nold-5\r\n");
    let main = terminal.snapshot();
    assert!(main.history_size() > 0);

    terminal.write(b"\x1b[?1049h\x1b[H\x1b[2J\x1b[3J");
    let alternate = terminal.snapshot();
    assert!(alternate.modes().contains(crate::mode::Modes::ALT_SCREEN));
    assert_eq!(alternate.history_size(), 0);

    terminal.write(b"\x1b[?1049l");
    let back = terminal.snapshot();
    assert_eq!(back.history_size(), main.history_size());
    assert!(
        screen_text(&back).iter().any(|line| line.contains("old-5")),
        "the main screen keeps its content after the alternate clear"
    );
}

#[test]
fn scrolling_back_and_returning_keeps_unsubmitted_bottom_input() {
    let terminal = terminal(20, 4, 20);
    terminal.write(b"one\r\ntwo\r\nthree\r\nfour\r\n");
    terminal.write(b"draft");
    terminal.scroll(Scroll::Top);
    let history = terminal.snapshot();
    assert!(history.is_scrolled_back());
    terminal.scroll(Scroll::Bottom);
    let bottom = terminal.snapshot();
    assert!(
        screen_text(&bottom)
            .iter()
            .any(|line| line.contains("draft"))
    );
}

#[test]
fn rapid_output_while_scrolled_keeps_complete_frames() {
    let terminal = terminal(20, 4, 5);
    for index in 0..20 {
        terminal.write(format!("seed-{index}\r\n").as_bytes());
    }
    terminal.scroll(Scroll::Delta(2));
    for index in 0..20 {
        terminal.write(format!("burst-{index}\r\n").as_bytes());
        let frame = terminal.snapshot();
        assert_eq!(frame.rows().len(), 4);
        assert!(frame.rows().iter().all(|row| !row.cells().is_empty()));
    }
}

#[test]
fn an_evicted_anchor_moves_like_xterm_after_the_offset_limit() {
    let terminal = terminal(20, 4, 5);
    for index in 0..20 {
        terminal.write(format!("line-{index}\r\n").as_bytes());
    }
    terminal.scroll(Scroll::Delta(2));
    let mut first_rows = Vec::new();
    for index in 20..28 {
        terminal.write(format!("line-{index}\r\n").as_bytes());
        first_rows.push(trimmed_row_text(&terminal.snapshot(), 0));
    }
    assert_eq!(&first_rows[..3], ["line-15", "line-15", "line-15"]);
    assert!(first_rows[3..].windows(2).all(|rows| rows[0] != rows[1]));
}

#[test]
fn in_place_updates_damage_only_their_rows() {
    let terminal = terminal(20, 5, 0);
    terminal.snapshot();

    // Move away from the cursor's row and rewrite a single cell there.
    terminal.write(b"\x1b[4;6Hz");
    let frame = terminal.snapshot();

    assert!(
        !frame.damage().is_full(),
        "no scrolling happened, so damage is per row"
    );
    let damaged = damaged_lines(&frame);
    assert!(
        damaged
            .iter()
            .any(|(line, left, right)| *line == 3 && *left <= 5 && *right >= 5),
        "the edited row must be damaged: {damaged:?}"
    );
    assert!(
        !damaged.iter().any(|(line, _, _)| *line == 1 || *line == 2),
        "rows that were not touched must not be damaged: {damaged:?}"
    );
}

#[test]
fn damage_is_consumed_by_a_snapshot_and_reset() {
    let terminal = terminal(20, 5, 0);
    terminal.snapshot();

    terminal.write(b"\x1b[1;1Hxyz");
    let edited = terminal.snapshot();
    assert!(
        damaged_lines(&edited)
            .iter()
            .any(|(line, left, right)| *line == 0 && *left == 0 && *right >= 2),
        "the editing frame must report the written columns: {:?}",
        damaged_lines(&edited)
    );

    // Nothing changed since; only the cursor cell itself may be damaged.
    let idle = terminal.snapshot();
    assert_eq!(
        damaged_lines(&idle),
        vec![(0, 3, 3)],
        "the previous frame's columns must not come back"
    );
}

#[test]
fn the_cursor_row_is_damaged_in_every_frame() {
    let terminal = terminal(20, 5, 0);
    terminal.snapshot();

    terminal.write(b"\x1b[3;1H");
    let moved = terminal.snapshot();
    assert!(
        damaged_lines(&moved).iter().any(|(line, _, _)| *line == 2),
        "the row the cursor moved to must be reported: {:?}",
        damaged_lines(&moved)
    );

    let idle = terminal.snapshot();
    assert!(
        damaged_lines(&idle).iter().any(|(line, _, _)| *line == 2),
        "the cursor row is part of every damaged frame, even without output"
    );
}

// ---------------------------------------------------------------------------
// Snapshot cost: visible lines, never the scrollback
// ---------------------------------------------------------------------------

#[test]
fn snapshot_copy_volume_depends_on_visible_lines_not_scrollback() {
    const COLUMNS: usize = 40;
    const LINES: usize = 24;
    const FED_LINES: usize = 12_000;

    let mut output = Vec::with_capacity(FED_LINES * 13);
    for index in 0..FED_LINES {
        output.extend_from_slice(format!("line {index:05}\r\n").as_bytes());
    }

    let small = terminal(COLUMNS, LINES, 1_000);
    let large = terminal(COLUMNS, LINES, 100_000);
    small.write(&output);
    large.write(&output);

    let small_frame = small.snapshot();
    let large_frame = large.snapshot();

    assert_eq!(small.scrollback(), 1_000);
    assert_eq!(large.scrollback(), 100_000);
    assert_eq!(
        small_frame.history_size(),
        1_000,
        "the small session is at its cap"
    );
    assert!(
        large_frame.history_size() > 10_000,
        "the large session holds far more history: {}",
        large_frame.history_size()
    );

    // The evaluation point: the same 24 visible rows cost the same copy
    // volume, and hold the same content, although one session keeps ten times
    // as much history as the other and a hundred times the capacity.
    assert_eq!(small_frame.cell_count(), LINES * COLUMNS);
    assert_eq!(large_frame.cell_count(), LINES * COLUMNS);
    assert_eq!(small_frame.cell_count(), large_frame.cell_count());
    assert_eq!(small_frame.line_count(), LINES);
    assert_eq!(large_frame.line_count(), LINES);
    assert_eq!(screen_text(&small_frame), screen_text(&large_frame));
    eprintln!(
        "snapshot copy: {} history lines held with a 1000-line cap vs {} with a 100000-line cap; \
         {} cells copied from each",
        small_frame.history_size(),
        large_frame.history_size(),
        small_frame.cell_count(),
    );
}

#[test]
fn a_scrolled_back_frame_still_copies_only_the_visible_rows() {
    const COLUMNS: usize = 40;
    const LINES: usize = 24;

    let terminal = terminal(COLUMNS, LINES, 100_000);
    for index in 0..12_000 {
        terminal.write(format!("line {index:05}\r\n").as_bytes());
    }
    let bottom = terminal.snapshot();
    assert!(!bottom.is_scrolled_back());
    assert!(bottom.is_scrolled_to_bottom());

    terminal.scroll(Scroll::Top);
    let top = terminal.snapshot();

    assert_eq!(top.display_offset(), top.history_size());
    assert!(top.is_scrolled_back());
    assert_eq!(top.cell_count(), LINES * COLUMNS);
    assert_eq!(top.line_count(), LINES);
    assert_ne!(screen_text(&top), screen_text(&bottom));
    assert_eq!(
        top.screen_row(0),
        None,
        "line zero is below the viewport when scrolled back"
    );
    assert_eq!(top.screen_row(-(top.display_offset() as i32)), Some(0));
    assert!(
        top.cursor().cell.is_none(),
        "the cursor is below the viewport while the user reads history"
    );
}

#[test]
fn screen_rows_follow_the_display_offset() {
    let terminal = terminal(10, 4, 100);
    for index in 0..10 {
        terminal.write(format!("line {index}\r\n").as_bytes());
    }
    terminal.scroll(Scroll::Delta(3));
    let frame = terminal.snapshot();

    assert_eq!(frame.display_offset(), 3);
    assert_eq!(frame.screen_row(-3), Some(0));
    assert_eq!(frame.screen_row(0), Some(3));
    assert_eq!(frame.screen_row(-4), None, "above the oldest visible line");
    assert_eq!(frame.screen_row(1), None, "below the viewport");

    terminal.scroll(Scroll::PageUp);
    assert_eq!(terminal.snapshot().display_offset(), 7);
    terminal.scroll(Scroll::PageDown);
    assert_eq!(terminal.snapshot().display_offset(), 3);
    terminal.scroll(Scroll::Top);
    assert!(terminal.snapshot().is_scrolled_to_top());
    terminal.scroll(Scroll::Bottom);
    assert!(terminal.snapshot().is_scrolled_to_bottom());
}

// ---------------------------------------------------------------------------
// Scrollback and resize
// ---------------------------------------------------------------------------

#[test]
fn scrollback_capacity_bounds_the_history() {
    let terminal = terminal(20, 3, 5);
    for index in 0..50 {
        terminal.write(format!("line {index}\r\n").as_bytes());
    }
    let frame = terminal.snapshot();

    assert_eq!(terminal.scrollback(), 5);
    assert_eq!(frame.history_size(), 5);
    assert_eq!(trimmed_row_text(&frame, 1), "line 49");
}

#[test]
fn changing_the_scrollback_capacity_drops_the_oldest_lines() {
    let terminal = terminal(20, 3, 50);
    for index in 0..50 {
        terminal.write(format!("line {index}\r\n").as_bytes());
    }
    terminal.snapshot();
    assert_eq!(terminal.snapshot().history_size(), 48);

    terminal.set_scrollback(2);
    let shrunk = terminal.snapshot();

    assert_eq!(terminal.scrollback(), 2);
    assert_eq!(shrunk.history_size(), 2);
    assert!(
        shrunk.damage().is_full(),
        "dropping history changes the whole screen"
    );
    assert_eq!(trimmed_row_text(&shrunk, 1), "line 49");
}

#[test]
fn changing_capacity_only_invalidates_history_when_rows_can_be_lost() {
    let model = terminal(20, 3, 50);
    for index in 0..10 {
        model.write(format!("line {index}\r\n").as_bytes());
    }
    model.scroll(Scroll::Top);
    let before = model.snapshot();
    for lines in [100, 100, 8] {
        model.set_scrollback(lines);
        let frame = model.snapshot();
        assert_eq!(
            frame.scrollback_generation(),
            before.scrollback_generation()
        );
        assert_eq!(trimmed_row_text(&frame, 0), "line 0");
    }
    model.set_scrollback(2);
    let frame = model.snapshot();
    assert!(frame.scrollback_generation() > before.scrollback_generation());
    assert_eq!(frame.display_offset(), 2);
    assert_eq!(trimmed_row_text(&frame, 0), "line 6");
}

#[test]
fn shrinking_on_the_alternate_screen_invalidates_hidden_primary_history() {
    let model = terminal(20, 3, 50);
    model.write(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n\x1b[?1049h");
    let before = model.snapshot();
    model.set_scrollback(2);
    assert!(model.snapshot().scrollback_generation() > before.scrollback_generation());
    model.write(b"\x1b[?1049l");
    assert_eq!(model.snapshot().history_size(), 2);
}

#[test]
fn resize_replaces_the_grid_and_damages_everything() {
    let terminal = terminal(10, 3, 0);
    terminal.write(b"hello");
    terminal.snapshot();

    terminal.resize(GridSize::new(20, 6), CellSize::new(9, 18));
    let frame = terminal.snapshot();

    assert_eq!(frame.grid(), GridSize::new(20, 6));
    assert_eq!(terminal.grid_size(), GridSize::new(20, 6));
    assert_eq!(frame.cell_size(), CellSize::new(9, 18));
    assert_eq!(frame.line_count(), 6);
    assert_eq!(frame.cell_count(), 20 * 6);
    assert!(
        frame.damage().is_full(),
        "a resize changes the row of every cell"
    );
    assert_eq!(trimmed_row_text(&frame, 0), "hello");
}

#[test]
fn resize_is_not_a_scrollback_cache_event_but_advances_the_content_version() {
    let terminal = terminal(20, 3, 100);
    terminal.write(b"one\r\ntwo\r\nthree\r\nfour\r\n");
    let before = terminal.snapshot().scrollback_generation();
    let content = terminal.content_version();

    terminal.resize(GridSize::new(10, 4), CellSize::default());

    assert_eq!(
        terminal.snapshot().scrollback_generation(),
        before,
        "the scrollback cache generation keeps its own meaning"
    );
    assert!(
        terminal.content_version() > content,
        "reflow moves rows, so the searchable text version must advance"
    );
}

#[test]
fn a_zero_sized_resize_is_clamped_instead_of_panicking() {
    let terminal = terminal(10, 3, 0);
    terminal.resize(GridSize::new(0, 0), CellSize::new(0, 0));
    let frame = terminal.snapshot();

    assert_eq!(frame.grid(), GridSize::new(2, 1));
    assert_eq!(frame.line_count(), 1);
    assert_eq!(frame.cell_count(), 2);
}

#[test]
fn a_one_column_grid_is_raised_to_two() {
    // Alacritty 0.26.0's reflow did not finish when the crash test resized a
    // terminal with wide characters in its history to one column, so the model
    // never represents such a grid. See the report's deviation section.
    assert_eq!(GridSize::new(1, 5), GridSize::new(2, 5));

    let terminal = terminal(1, 5, 0);
    terminal.write("中中中".as_bytes());
    let frame = terminal.snapshot();
    assert_eq!(frame.grid().columns, 2);
    assert_eq!(frame.cell_count(), 2 * 5);
}

#[test]
fn a_size_built_from_its_fields_is_clamped_too() {
    // The fields of `GridSize` are public, so a view can build a one-column,
    // zero-row size without `GridSize::new`. The model must clamp it anyway,
    // on creation and on resize, before Alacritty sees it.
    let narrow = GridSize {
        columns: 1,
        screen_lines: 0,
    };
    let terminal = Terminal::new(Config::default(), narrow, CELL);
    terminal.write("中中中".as_bytes());
    assert_eq!(terminal.snapshot().grid(), GridSize::new(2, 1));

    terminal.resize(
        GridSize {
            columns: 20,
            screen_lines: 4,
        },
        CELL,
    );
    terminal.write("中中中".as_bytes());
    terminal.resize(narrow, CELL);
    let frame = terminal.snapshot();
    assert_eq!(frame.grid(), GridSize::new(2, 1));
    assert_eq!(frame.cell_count(), 2);
}

#[test]
fn the_bottom_line_flag_tracks_content_in_the_last_row() {
    let terminal = terminal(10, 3, 0);
    terminal.write(b"a");
    assert!(!terminal.snapshot().bottom_line_occupied());

    terminal.write(b"\x1b[3;1Hb");
    assert!(terminal.snapshot().bottom_line_occupied());
}

// ---------------------------------------------------------------------------
// Intents
// ---------------------------------------------------------------------------

#[test]
fn title_and_bell_arrive_as_intents() {
    let subject = terminal(20, 5, 0);

    subject.write(b"\x1b]0;a title\x07");
    let intents = subject.drain_intents();
    assert!(matches!(&intents[..], [Intent::Title(title)] if title == "a title"));

    subject.write(b"\x07");
    let intents = subject.drain_intents();
    assert!(matches!(&intents[..], [Intent::Bell]));

    subject.set_scrollback(500);
    let intents = subject.drain_intents();
    assert!(
        matches!(&intents[..], [Intent::Title(title)] if title == "a title"),
        "changing options re-announces the current title: {intents:?}"
    );

    let fresh = terminal(20, 5, 0);
    fresh.set_scrollback(500);
    assert!(
        matches!(&fresh.drain_intents()[..], [Intent::TitleReset]),
        "a session that never set a title reports the default"
    );
}

#[test]
fn device_queries_are_answered_as_pty_writes() {
    let terminal = terminal(20, 5, 0);

    terminal.write(b"\x1b[c");
    assert_eq!(
        write_replies(terminal.drain_intents()),
        vec![b"\x1b[?6c".to_vec()]
    );

    terminal.write(b"\x1b[6n");
    assert_eq!(
        write_replies(terminal.drain_intents()),
        vec![b"\x1b[1;1R".to_vec()]
    );

    terminal.write(b"\x1b[5n");
    assert_eq!(
        write_replies(terminal.drain_intents()),
        vec![b"\x1b[0n".to_vec()]
    );

    terminal.write(b"\x1b[>c");
    let replies = write_replies(terminal.drain_intents());
    assert_eq!(replies.len(), 1);
    assert!(replies[0].starts_with(b"\x1b[>0;"));
    assert!(replies[0].ends_with(b"c"));

    assert!(
        terminal.drain_intents().is_empty(),
        "a drained queue stays empty until the next event"
    );
}

#[test]
fn clipboard_stores_are_intents_and_reads_are_denied_by_default() {
    let terminal = terminal(20, 5, 0);

    terminal.write(b"\x1b]52;c;aGVsbG8=\x07");
    let intents = terminal.drain_intents();
    assert!(matches!(
        &intents[..],
        [Intent::ClipboardStore { clipboard: Clipboard::Clipboard, text }] if text == "hello"
    ));

    // Reading is a paste the user did not ask for, so the default policy drops
    // the request instead of producing an intent.
    terminal.write(b"\x1b]52;c;?\x07");
    assert!(terminal.drain_intents().is_empty());
}

#[test]
fn clipboard_reads_can_be_answered_when_the_caller_allows_them() {
    let terminal = Terminal::new(
        Config {
            clipboard: ClipboardPolicy::CopyAndPaste,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );

    terminal.write(b"\x1b]52;c;?\x07");
    let intents = terminal.drain_intents();
    let [Intent::ClipboardRead { clipboard, format }] = &intents[..] else {
        panic!("expected one clipboard read intent, got {intents:?}");
    };
    assert_eq!(*clipboard, Clipboard::Clipboard);
    assert_eq!(format.format("hi"), b"\x1b]52;c;aGk=\x07".to_vec());
}

#[test]
fn the_clipboard_policy_applies_per_direction() {
    let disabled = Terminal::new(
        Config {
            clipboard: ClipboardPolicy::Disabled,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    disabled.write(b"\x1b]52;c;aGVsbG8=\x07");
    disabled.write(b"\x1b]52;c;?\x07");
    assert!(
        disabled.drain_intents().is_empty(),
        "a disabled clipboard ignores both directions"
    );

    let paste_only = Terminal::new(
        Config {
            clipboard: ClipboardPolicy::PasteOnly,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    paste_only.write(b"\x1b]52;c;aGVsbG8=\x07");
    assert!(
        paste_only.drain_intents().is_empty(),
        "storing is not allowed"
    );
    paste_only.write(b"\x1b]52;c;?\x07");
    assert!(matches!(
        &paste_only.drain_intents()[..],
        [Intent::ClipboardRead { .. }]
    ));
}

#[test]
fn color_queries_are_answered_from_the_palette_by_the_caller() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"\x1b]11;?\x07");

    let intents = terminal.drain_intents();
    let [Intent::ColorRequest { index, format }] = &intents[..] else {
        panic!("expected one color request, got {intents:?}");
    };
    // 257 is the background slot of the 269-entry palette Alacritty indexes
    // (256 foreground, 257 background, 258 cursor).
    assert_eq!(*index, 257);
    assert_eq!(
        format.format(Rgb {
            r: 0x12,
            g: 0x34,
            b: 0x56
        }),
        b"\x1b]11;rgb:1212/3434/5656\x07".to_vec()
    );
}

#[test]
fn window_size_queries_are_answered_from_the_snapshot() {
    let terminal = terminal(10, 3, 0);
    terminal.write(b"\x1b[14t");

    let intents = terminal.drain_intents();
    let [Intent::WindowSizeRequest { format }] = &intents[..] else {
        panic!("expected one window size request, got {intents:?}");
    };
    let frame = terminal.snapshot();
    assert_eq!(
        format.format(frame.window_size()),
        b"\x1b[4;48;80t".to_vec()
    );
}

#[test]
fn cursor_style_changes_report_blinking_and_shape() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"\x1b[5 q");

    let intents = terminal.drain_intents();
    assert!(matches!(&intents[..], [Intent::CursorBlinkingChanged]));
    let frame = terminal.snapshot();
    assert_eq!(frame.cursor().shape, CursorShape::Beam);
    assert!(frame.cursor().blinking);
}

#[test]
fn an_application_cursor_override_wins_and_reset_returns_to_the_configured_shape() {
    let terminal = Terminal::new(
        Config {
            cursor_shape: CursorShape::Beam,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Beam);

    // DECSCUSR 4 is the steady underline; the configured bar does not win.
    terminal.write(b"\x1b[4 q");
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Underline);

    // DECSCUSR 0 clears the override, as vte maps it to `None`.
    terminal.write(b"\x1b[0 q");
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Beam);
}

#[test]
fn changing_the_default_cursor_shape_keeps_an_active_override_until_reset() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"\x1b[2 q");
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Block);

    terminal.set_default_cursor_shape(CursorShape::Underline);
    assert_eq!(
        terminal.snapshot().cursor().shape,
        CursorShape::Block,
        "a live application override survives a settings change"
    );

    terminal.write(b"\x1b[0 q");
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Underline);
}

#[test]
fn enabled_cursor_blinking_stays_blinking_across_steady_decscusr_while_keeping_shape() {
    let terminal = Terminal::new(
        Config {
            cursor_shape: CursorShape::Block,
            cursor_blinking: true,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    assert!(terminal.snapshot().cursor().blinking);

    // DECSCUSR 6 requests a steady beam: shape changes, while enabled blink stays on.
    terminal.write(b"\x1b[6 q");
    let after_beam = terminal.snapshot();
    assert_eq!(after_beam.cursor().shape, CursorShape::Beam);
    assert!(after_beam.cursor().blinking);

    // DECSCUSR 2 requests a steady block (as vim often leaves on exit).
    terminal.write(b"\x1b[2 q");
    let after_block = terminal.snapshot();
    assert_eq!(after_block.cursor().shape, CursorShape::Block);
    assert!(after_block.cursor().blinking);

    // DECSCUSR 0 clears the shape override and keeps blinking enabled.
    terminal.write(b"\x1b[0 q");
    let after_reset = terminal.snapshot();
    assert_eq!(after_reset.cursor().shape, CursorShape::Block);
    assert!(after_reset.cursor().blinking);
}

#[test]
fn disabled_cursor_blinking_is_steady_by_default_but_honors_program_blink_requests() {
    let terminal = terminal(20, 5, 0);
    assert!(!terminal.snapshot().cursor().blinking);

    // DECSCUSR 1 explicitly requests a blinking block.
    terminal.write(b"\x1b[1 q");
    assert!(terminal.snapshot().cursor().blinking);

    // DECSCUSR 2 returns to steady.
    terminal.write(b"\x1b[2 q");
    assert!(!terminal.snapshot().cursor().blinking);

    // DECSCUSR 5 requests blinking beam, and DECSCUSR 0 returns to steady default.
    terminal.write(b"\x1b[5 q");
    assert!(terminal.snapshot().cursor().blinking);
    terminal.write(b"\x1b[0 q");
    assert!(!terminal.snapshot().cursor().blinking);
}

#[test]
fn toggling_default_cursor_blinking_updates_steady_overrides_and_keeps_explicit_blink() {
    let terminal = terminal(20, 5, 0);
    // Program leaves a steady block override (DECSCUSR 2).
    terminal.write(b"\x1b[2 q");
    assert!(!terminal.snapshot().cursor().blinking);

    // Turning cursor blinking on takes effect immediately even with DECSCUSR 2 active.
    terminal.set_default_cursor_blinking(true);
    assert!(terminal.snapshot().cursor().blinking);

    // Turning cursor blinking back off returns to steady while DECSCUSR 2 is active.
    terminal.set_default_cursor_blinking(false);
    assert!(!terminal.snapshot().cursor().blinking);

    // Turning blinking off still honors an explicit blinking override (DECSCUSR 1) until reset.
    terminal.set_default_cursor_blinking(true);
    terminal.write(b"\x1b[1 q");
    terminal.set_default_cursor_blinking(false);
    assert!(
        terminal.snapshot().cursor().blinking,
        "an explicit blinking override survives turning default blink off"
    );

    terminal.write(b"\x1b[0 q");
    assert!(!terminal.snapshot().cursor().blinking);
}

#[test]
fn soft_reset_clears_stale_decscusr_shape_and_blinking_overrides() {
    let terminal = Terminal::new(
        Config {
            cursor_shape: CursorShape::Underline,
            cursor_blinking: false,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    terminal.write(b"\x1b[5 q");
    let overridden = terminal.snapshot();
    assert_eq!(overridden.cursor().shape, CursorShape::Beam);
    assert!(overridden.cursor().blinking);

    terminal.soft_reset();
    let restored = terminal.snapshot();
    assert_eq!(restored.cursor().shape, CursorShape::Underline);
    assert!(!restored.cursor().blinking);
}

#[test]
fn a_hidden_cursor_is_reported_and_restores_the_default_shape() {
    let terminal = Terminal::new(
        Config {
            cursor_shape: CursorShape::Underline,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    terminal.write(b"\x1b[?25l");
    let frame = terminal.snapshot();
    assert_eq!(frame.cursor().shape, CursorShape::Hidden);
    assert!(!frame.cursor().is_visible());

    terminal.write(b"\x1b[?25h");
    assert_eq!(terminal.snapshot().cursor().shape, CursorShape::Underline);
}

#[test]
fn the_kitty_keyboard_protocol_is_opt_in() {
    let off = terminal(20, 5, 0);
    off.write(b"\x1b[>1u");
    assert!(
        !off.snapshot()
            .modes()
            .contains(Modes::DISAMBIGUATE_ESC_CODES)
    );
    assert!(write_replies(off.drain_intents()).is_empty());

    let on = Terminal::new(
        Config {
            kitty_keyboard: true,
            ..Config::default()
        },
        GridSize::new(20, 5),
        CELL,
    );
    on.write(b"\x1b[>1u");
    assert!(
        on.snapshot()
            .modes()
            .contains(Modes::DISAMBIGUATE_ESC_CODES)
    );

    on.write(b"\x1b[?u");
    assert_eq!(
        write_replies(on.drain_intents()),
        vec![b"\x1b[?1u".to_vec()]
    );
}

#[test]
fn modes_follow_the_output() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"\x1b[?1h\x1b[?2004h\x1b[?1002h\x1b[4h");
    let frame = terminal.snapshot();

    assert!(frame.modes().contains(Modes::APP_CURSOR));
    assert!(frame.modes().contains(Modes::BRACKETED_PASTE));
    assert!(frame.modes().contains(Modes::MOUSE_DRAG));
    assert!(frame.modes().intersects(Modes::MOUSE_MODE));
    assert!(frame.modes().contains(Modes::INSERT));

    terminal.write(b"\x1b[?1003h");
    assert!(terminal.snapshot().modes().contains(Modes::MOUSE_MOTION));
}

#[test]
fn mode_bits_match_the_pinned_alacritty() {
    let pairs = [
        (Modes::SHOW_CURSOR, TermMode::SHOW_CURSOR),
        (Modes::APP_CURSOR, TermMode::APP_CURSOR),
        (Modes::APP_KEYPAD, TermMode::APP_KEYPAD),
        (Modes::MOUSE_REPORT_CLICK, TermMode::MOUSE_REPORT_CLICK),
        (Modes::BRACKETED_PASTE, TermMode::BRACKETED_PASTE),
        (Modes::SGR_MOUSE, TermMode::SGR_MOUSE),
        (Modes::MOUSE_MOTION, TermMode::MOUSE_MOTION),
        (Modes::LINE_WRAP, TermMode::LINE_WRAP),
        (Modes::LINE_FEED_NEW_LINE, TermMode::LINE_FEED_NEW_LINE),
        (Modes::ORIGIN, TermMode::ORIGIN),
        (Modes::INSERT, TermMode::INSERT),
        (Modes::FOCUS_IN_OUT, TermMode::FOCUS_IN_OUT),
        (Modes::ALT_SCREEN, TermMode::ALT_SCREEN),
        (Modes::MOUSE_DRAG, TermMode::MOUSE_DRAG),
        (Modes::UTF8_MOUSE, TermMode::UTF8_MOUSE),
        (Modes::ALTERNATE_SCROLL, TermMode::ALTERNATE_SCROLL),
        (Modes::VI, TermMode::VI),
        (Modes::URGENCY_HINTS, TermMode::URGENCY_HINTS),
        (
            Modes::DISAMBIGUATE_ESC_CODES,
            TermMode::DISAMBIGUATE_ESC_CODES,
        ),
        (Modes::REPORT_EVENT_TYPES, TermMode::REPORT_EVENT_TYPES),
        (
            Modes::REPORT_ALTERNATE_KEYS,
            TermMode::REPORT_ALTERNATE_KEYS,
        ),
        (
            Modes::REPORT_ALL_KEYS_AS_ESC,
            TermMode::REPORT_ALL_KEYS_AS_ESC,
        ),
        (
            Modes::REPORT_ASSOCIATED_TEXT,
            TermMode::REPORT_ASSOCIATED_TEXT,
        ),
        (Modes::MOUSE_MODE, TermMode::MOUSE_MODE),
    ];
    for (ours, theirs) in pairs {
        assert_eq!(
            ours.bits(),
            theirs.bits(),
            "{ours:?} does not match Alacritty"
        );
    }
}

// ---------------------------------------------------------------------------
// Selection and search
// ---------------------------------------------------------------------------

#[test]
fn selecting_a_word_reports_the_range_and_the_text() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"hello\r\nworld");
    terminal.snapshot();

    terminal.select(SelectionKind::Simple, GridPoint::new(0, 0), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 4), Side::Right);
    let frame = terminal.snapshot();

    assert_eq!(
        frame.selection(),
        Some(SelectionRange {
            start: GridPoint::new(0, 0),
            end: GridPoint::new(0, 4),
            block: false,
        })
    );
    assert_eq!(terminal.selection_text(), Some("hello".to_string()));

    terminal.clear_selection();
    assert_eq!(terminal.snapshot().selection(), None);
    assert_eq!(terminal.selection_text(), None);
}

#[test]
fn words_use_the_tauri_client_word_separators() {
    let first = terminal(40, 5, 0);
    first.write(b"foo:bar|baz<qux> tail");
    first.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(first.selection_text().as_deref(), Some("foo:bar|baz<qux>"));

    let second = terminal(40, 5, 0);
    second.write(b"foo'bar baz");
    second.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(second.selection_text().as_deref(), Some("foo"));
}

#[test]
fn a_pipe_stays_inside_a_word() {
    let terminal = terminal(40, 5, 0);
    terminal.write(b"foo|bar baz");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("foo|bar"));
}

#[test]
fn a_bracket_click_expands_by_separator_not_by_bracket_search() {
    let terminal = terminal(40, 5, 0);
    terminal.write(b"(hello) world");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("(hello"));
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 1), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("hello"));
}

#[test]
fn clicking_a_space_selects_only_the_contiguous_spaces() {
    let terminal = terminal(40, 5, 0);
    terminal.write(b"foo   bar");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 4), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("   "));
}

#[test]
fn a_comma_and_a_quote_expand_outward() {
    let first = terminal(40, 5, 0);
    first.write(b"foo,bar baz");
    first.select(SelectionKind::Semantic, GridPoint::new(0, 3), Side::Left);
    assert_eq!(first.selection_text().as_deref(), Some("foo,bar"));

    let quoted = terminal(40, 5, 0);
    quoted.write(br#"say "hi""#);
    quoted.select(SelectionKind::Semantic, GridPoint::new(0, 4), Side::Left);
    assert_eq!(quoted.selection_text().as_deref(), Some("\"hi"));
}

fn point_of_text(terminal: &Terminal, text: &str) -> GridPoint {
    let frame = terminal.snapshot();
    let wanted: Vec<char> = text.chars().collect();
    for (row_index, row) in frame.rows().iter().enumerate() {
        let cells: Vec<char> = row.cells().iter().map(|cell| cell.ch).collect();
        for start in 0..cells.len() {
            if cells.get(start..start + wanted.len()) == Some(&wanted[..]) {
                return GridPoint::new(frame.grid_line(row_index).expect("visible row"), start);
            }
        }
    }
    panic!("{text:?} is not on screen");
}

#[test]
fn a_semantic_selection_follows_output_scroll_then_drag() {
    let terminal = terminal(20, 6, 100);
    terminal.write(b"alpha beta");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.write(b"\r\none\r\ntwo\r\nthree\r\nfour\r\nfive");
    terminal.scroll(Scroll::Top);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn a_semantic_selection_follows_resize_then_drag() {
    let terminal = terminal(20, 6, 10);
    terminal.write(b"alpha beta");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.resize(GridSize::new(20, 4), CellSize::default());
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn a_word_selection_stays_anchored_through_output_and_resize() {
    let terminal = terminal(20, 6, 100);
    terminal.write(b"alpha beta");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));

    terminal.write(b"\r\none\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix");
    terminal.resize(GridSize::new(20, 4), CellSize::default());
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha"),
        "the word must still be anchored after output scrolls and the grid resizes"
    );
    terminal.scroll(Scroll::Top);
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn shrinking_scrollback_past_the_word_does_not_reuse_a_stale_anchor() {
    let terminal = terminal(20, 4, 20);
    terminal.write(b"alpha beta");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));

    terminal.write(b"\r\none\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix");
    terminal.set_scrollback(0);
    assert_eq!(terminal.selection_text(), None);
    assert_eq!(terminal.snapshot().selection(), None);

    let current = point_of_text(&terminal, "six");
    terminal.extend_selection(current, Side::Left);
    assert_eq!(
        terminal.selection_text(),
        None,
        "an evicted anchor must not turn into a selection at the pointer"
    );
}

#[test]
fn a_word_selection_survives_scrollback_eviction() {
    let terminal = terminal(20, 4, 2);
    terminal.write(b"old\r\nalpha beta");
    terminal.select(SelectionKind::Semantic, GridPoint::new(1, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));

    terminal.write(b"\r\none\r\ntwo\r\nthree\r\nfour\r\nfive");
    terminal.scroll(Scroll::Top);
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha"),
        "evicting earlier lines must move the word anchor, not lose it"
    );
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn output_during_a_word_drag_returns_display_and_copy_to_the_anchor() {
    let terminal = terminal(40, 5, 10);
    terminal.write(b"alpha beta gamma");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 11), Side::Left);
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha beta gamma")
    );
    terminal.write(b"\r\nnext");
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha"),
        "output drops the stale drag endpoint and keeps the anchor"
    );
    terminal.finish_selection();
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha"),
        "finishing with no drag must not write a stale endpoint"
    );
    let beta = point_of_text(&terminal, "beta");

    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn resize_during_a_word_drag_returns_display_and_copy_to_the_anchor() {
    let terminal = terminal(40, 5, 10);
    terminal.write(b"alpha beta gamma");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 11), Side::Left);
    terminal.resize(GridSize::new(40, 6), CellSize::default());
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn set_scrollback_during_a_word_drag_returns_display_and_copy_to_the_anchor() {
    let terminal = terminal(40, 5, 100);
    terminal.write(b"alpha beta gamma");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 11), Side::Left);
    terminal.set_scrollback(50);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha"));
    let beta = point_of_text(&terminal, "beta");
    terminal.extend_selection(beta, Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
}

#[test]
fn a_word_drag_shrinks_and_reverses_from_its_fixed_anchor() {
    let terminal = terminal(40, 5, 0);
    terminal.write(b"alpha beta gamma");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 6), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
    terminal.extend_selection(GridPoint::new(0, 11), Side::Left);
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha beta gamma")
    );
    terminal.extend_selection(GridPoint::new(0, 6), Side::Left);
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("alpha beta"),
        "dragging back must not keep the old longer range"
    );
}

#[test]
fn a_word_drag_rebuilds_from_the_anchor_when_crossing_it() {
    let terminal = terminal(40, 5, 0);
    terminal.write(b"alpha beta gamma");
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 6), Side::Left);
    terminal.extend_selection(GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("alpha beta"));
    terminal.extend_selection(GridPoint::new(0, 11), Side::Left);
    assert_eq!(
        terminal.selection_text().as_deref(),
        Some("beta gamma"),
        "the base stays the initially clicked word, not the earlier left word"
    );
}

#[test]
fn a_wide_character_at_a_line_end_carries_its_word_to_the_next_line() {
    let terminal = terminal(4, 4, 0);
    terminal.write("ab\u{4f60}cd".as_bytes());
    terminal.select(SelectionKind::Semantic, GridPoint::new(0, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("ab\u{4f60}cd"));
}

#[test]
fn a_comma_at_a_wrap_boundary_does_not_merge_the_next_word() {
    let terminal = terminal(4, 4, 0);
    terminal.write(b"abc,def");
    terminal.select(SelectionKind::Semantic, GridPoint::new(1, 0), Side::Left);
    assert_eq!(terminal.selection_text().as_deref(), Some("def"));
}

#[test]
fn a_selection_exists_from_the_press_until_it_is_cleared() {
    let terminal = terminal(20, 5, 0);
    terminal.write(b"hello");
    assert!(!terminal.has_selection());
    terminal.select(SelectionKind::Simple, GridPoint::new(0, 0), Side::Left);
    assert!(terminal.has_selection());
    terminal.clear_selection();
    assert!(!terminal.has_selection());
}

#[test]
fn mouse_reporting_can_be_cleared_only_while_a_mode_is_on() {
    let terminal = terminal(20, 5, 0);
    assert!(!terminal.is_mouse_reporting());
    assert!(!terminal.clear_mouse_reporting());

    terminal.write(b"\x1b[?1002h\x1b[?1006h");
    assert!(terminal.is_mouse_reporting());
    assert!(terminal.clear_mouse_reporting());
    assert!(!terminal.is_mouse_reporting());
    assert!(!terminal.clear_mouse_reporting());
}

#[test]
fn extending_without_a_selection_does_nothing() {
    let terminal = terminal(20, 5, 0);
    terminal.extend_selection(GridPoint::new(0, 3), Side::Right);

    assert_eq!(terminal.snapshot().selection(), None);
    assert_eq!(terminal.selection_text(), None);
}

#[test]
fn a_selection_range_knows_which_cells_it_covers() {
    let reading_order = SelectionRange {
        start: GridPoint::new(0, 4),
        end: GridPoint::new(2, 3),
        block: false,
    };
    assert!(!reading_order.contains(GridPoint::new(0, 3)));
    assert!(reading_order.contains(GridPoint::new(0, 4)));
    assert!(
        reading_order.contains(GridPoint::new(1, 0)),
        "middle lines are covered whole"
    );
    assert!(reading_order.contains(GridPoint::new(2, 3)));
    assert!(!reading_order.contains(GridPoint::new(2, 4)));

    let block = SelectionRange {
        start: GridPoint::new(2, 4),
        end: GridPoint::new(4, 8),
        block: true,
    };
    assert!(block.contains(GridPoint::new(3, 6)));
    assert!(
        !block.contains(GridPoint::new(3, 2)),
        "a block keeps its columns"
    );
    assert!(!block.contains(GridPoint::new(5, 6)));
}

#[test]
fn search_finds_matches_in_both_directions() {
    let terminal = terminal(20, 3, 0);
    terminal.write(b"foo bar foo");
    terminal.snapshot();

    let mut search = Search::new("foo").expect("pattern compiles");

    let first = terminal
        .find_next(&mut search, GridPoint::new(0, 0), SearchDirection::Forward)
        .expect("first match");
    assert_eq!(first.start, GridPoint::new(0, 0));
    assert_eq!(first.end, GridPoint::new(0, 2));

    let second = terminal
        .find_next(&mut search, GridPoint::new(0, 1), SearchDirection::Forward)
        .expect("second match");
    assert_eq!(second.start, GridPoint::new(0, 8));

    let previous = terminal
        .find_next(&mut search, GridPoint::new(0, 3), SearchDirection::Backward)
        .expect("previous match");
    assert_eq!(previous.start, GridPoint::new(0, 0));
}

#[test]
fn search_finds_text_in_the_scrollback() {
    let terminal = terminal(20, 4, 100);
    terminal.write(b"needle in history\r\nmore output\r\nand more\r\nlast\r\n");
    terminal.snapshot();

    let mut search = Search::new("needle").expect("pattern compiles");
    let found = terminal
        .find_next(&mut search, GridPoint::new(-1, 0), SearchDirection::Forward)
        .expect("match in the scrollback");

    assert!(
        found.start.line < 0,
        "the match is above the screen: {found:?}"
    );
}

#[test]
fn a_search_match_range_contains_the_cells_it_spans() {
    let range = GridRange::new(GridPoint::new(0, 3), GridPoint::new(1, 2));

    assert!(range.contains(GridPoint::new(0, 3)));
    assert!(
        range.contains(GridPoint::new(1, 0)),
        "the wrapped part of the match is covered"
    );
    assert!(!range.contains(GridPoint::new(0, 2)));
    assert!(!range.contains(GridPoint::new(1, 3)));
}

#[test]
fn an_invalid_search_pattern_is_an_error_not_a_panic() {
    let error = match Search::new("[") {
        Ok(_) => panic!("an unterminated character class must not compile"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("invalid search pattern"));
}

// ---------------------------------------------------------------------------
// Threading
// ---------------------------------------------------------------------------

#[test]
fn the_model_can_be_shared_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Terminal>();
    assert_send_sync::<Snapshot>();
}

#[test]
fn writing_and_taking_frames_from_two_threads_do_not_deadlock() {
    let terminal = Arc::new(terminal(20, 6, 100));
    let (done_sender, done_receiver) = mpsc::channel();

    let writer = {
        let terminal = Arc::clone(&terminal);
        std::thread::spawn(move || {
            for index in 0..5_000 {
                terminal.write(format!("line {index}\r\n").as_bytes());
                let _ = terminal.drain_intents();
            }
            done_sender.send(()).expect("signal the writer finished");
        })
    };

    let mut frames = 0;
    for _ in 0..500 {
        let frame = terminal.snapshot();
        assert_eq!(frame.line_count(), 6);
        assert_eq!(frame.cell_count(), 20 * 6);
        frames += 1;
    }

    writer.join().expect("writer thread");
    done_receiver.recv().expect("writer signalled completion");
    assert_eq!(frames, 500);
}

// ---------------------------------------------------------------------------
// Crash tests
// ---------------------------------------------------------------------------

/// A deliberately hostile set of inputs: truncated sequences, overlong
/// parameters, malformed strings and invalid UTF-8.
const BOUNDARY_SEQUENCES: &[&[u8]] = &[
    b"\x1b",
    b"\x1b[",
    b"\x1b[1;",
    b"\x1b[?",
    b"\x1b[?2",
    b"\x1b]0;unterminated title",
    b"\x1b]0;title\x07",
    b"\x1b]52;c;*\x07",
    b"\x1b]52;c;!!!not base64!!!\x07",
    b"\x1b]52;c;\x07",
    b"\x1b]8;;https://example.com\x1b\\link\x1b]8;;\x1b\\",
    b"\x1b]8;;unterminated",
    b"\x1bP+q",
    b"\x1bP+q436f\x1b\\",
    b"\x1bP1$r",
    b"\x1b[999999999999999999999999m",
    b"\x1b[38;5;999m",
    b"\x1b[38;2;300;300;300m",
    b"\x1b[58;5;300m",
    b"\x1b[1000000;1000000H",
    b"\x1b[1000000;1000000r",
    b"\x1b[?2026h",
    b"\x1b[?2026h\x1b[?2026l",
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?1000h\x1b[?1006h",
    b"\x1b[?1000l\x1b[?1006l",
    b"\x1b[5 q",
    b"\x1b[0 q",
    b"\x1b[?1;2;3;4;5;6;7;8;9;10c",
    b"\x00\x01\x02\x03\x04\x05",
    b"\x7f\x9b\x9c\x9d",
    b"\xff\xfe\x80",
    b"\xf0\x9f",
    b"\xed\xa0\x80",
    b"\x1b[4h\x1b[4l",
    b"\x1b[?7l\x1b[?7h",
    b"\x1b[2J\x1b[H",
    b"\x1b[3;3H\x1b[1K",
    b"\x1b(B\x1b)0",
    b"\x1b#8",
    b"\x1b[18t",
    b"\x1b[14t",
    b"\x1b]11;?\x07",
    b"\x1b]10;?\x07",
];

#[test]
fn boundary_sequences_are_absorbed() {
    let terminal = terminal(12, 4, 32);

    for sequence in BOUNDARY_SEQUENCES {
        // Once as a whole batch, once byte by byte, because a session reader
        // can split anywhere.
        terminal.write(sequence);
        for byte in *sequence {
            terminal.write(&[*byte]);
        }
        let frame = terminal.snapshot();
        assert_eq!(frame.line_count(), 4);
        assert_eq!(frame.cell_count(), 12 * 4);
        let _ = terminal.drain_intents();
    }
}

#[test]
fn overlong_parameters_and_strings_are_absorbed() {
    let terminal = terminal(12, 4, 32);

    let mut parameters = b"\x1b[".to_vec();
    parameters.extend(std::iter::repeat_n(b'9', 200_000));
    parameters.push(b'm');
    terminal.write(&parameters);

    let mut unterminated_osc = b"\x1b]0;".to_vec();
    unterminated_osc.extend(std::iter::repeat_n(b'x', 200_000));
    terminal.write(&unterminated_osc);

    let mut unterminated_dcs = b"\x1bP+q".to_vec();
    unterminated_dcs.extend(std::iter::repeat_n(b'4', 200_000));
    terminal.write(&unterminated_dcs);

    let frame = terminal.snapshot();
    assert_eq!(frame.line_count(), 4);
    assert_eq!(frame.cell_count(), 12 * 4);
}

/// A deterministic SplitMix64 generator, so any failure can be replayed from
/// the seed in the report. No new dependency is needed for this.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next() % bound as u64) as usize
    }
}

/// Bytes that frequently start or continue an escape sequence, mixed with
/// plain text and bytes that are invalid UTF-8.
const HOSTILE_BYTES: &[u8] = b"\x1b[]PpXx0123456789;:?<>=!\"#$%&'()*+,-./\\ \x07\x08\x09\x0a\x0d\x7f\x9b\x9c\xc3\xa9\xe4\xb8\xad\xf0\x9f\xff\xfe\x80abcXYZ";

fn hostile_bytes(rng: &mut Rng, length: usize) -> Vec<u8> {
    (0..length)
        .map(|_| HOSTILE_BYTES[rng.below(HOSTILE_BYTES.len())])
        .collect()
}

fn random_resize(terminal: &Terminal, rng: &mut Rng) -> GridSize {
    let grid = GridSize::new(1 + rng.below(40), 1 + rng.below(12));
    let cell = CellSize::new(1 + rng.below(20) as u16, 1 + rng.below(30) as u16);
    terminal.resize(grid, cell);
    grid
}

fn random_scroll_or_select(terminal: &Terminal, rng: &mut Rng) {
    match rng.below(5) {
        0 => terminal.scroll(Scroll::Delta(-(rng.below(40) as i32))),
        1 => terminal.scroll(Scroll::Delta(rng.below(40) as i32)),
        2 => terminal.scroll(Scroll::Top),
        3 => terminal.scroll(Scroll::Bottom),
        _ => {
            let point = GridPoint::new(rng.below(20) as i32 - 10, rng.below(40));
            terminal.select(SelectionKind::Simple, point, Side::Left);
            terminal.extend_selection(point, Side::Right);
            terminal.clear_selection();
        }
    }
}

fn assert_frame_shape(frame: &Snapshot, grid: GridSize) {
    assert_eq!(frame.line_count(), grid.screen_lines);
    assert_eq!(frame.cell_count(), grid.screen_lines * grid.columns);
    assert!(frame.rows().iter().all(|row| row.len() == grid.columns));
    assert!(frame.cursor().point.column < grid.columns);
}

/// P0-09's crash test: a hundred thousand hostile input groups must not
/// panic, and the model must keep producing well-formed frames throughout.
///
/// The seed and the elapsed time are printed so the report can quote them and
/// a failure can be reproduced. Print them with `-- --nocapture`.
#[test]
fn absorbs_a_hundred_thousand_hostile_inputs_without_panicking() {
    const SEED: u64 = 0x0E09_2026_1105_0001;
    const GROUPS: usize = 100_000;

    let started = Instant::now();
    let mut rng = Rng::new(SEED);
    let mut grid = GridSize::new(20, 8);
    let terminal = terminal(grid.columns, grid.screen_lines, 256);

    for group in 0..GROUPS {
        match rng.below(10) {
            0 => grid = random_resize(&terminal, &mut rng),
            1 => random_scroll_or_select(&terminal, &mut rng),
            2..=4 => terminal.write(BOUNDARY_SEQUENCES[rng.below(BOUNDARY_SEQUENCES.len())]),
            _ => {
                let length = 1 + rng.below(96);
                let bytes = hostile_bytes(&mut rng, length);
                terminal.write(&bytes);
            }
        }
        let _ = terminal.drain_intents();

        if group % 1_024 == 0 {
            let frame = terminal.snapshot();
            assert_frame_shape(&frame, grid);
        }
    }

    let elapsed = started.elapsed();
    eprintln!(
        "hostile input crash test: seed={SEED:#x} groups={GROUPS} elapsed={elapsed:.2?} \
         grid={grid:?}",
    );
}

#[test]
fn resize_keeps_zle_multiline_prompt_at_its_repaint_origin() {
    let model = terminal(48, 8, 100);
    let history = "previous command output must survive width changes";
    let redraw = |width| {
        format!(
            "{:<pad$}12:34:56\r\n> echo abc",
            "~/path/logs",
            pad = width - 9
        )
    };
    model.write(format!("{history}\r\n\x1b]133;A;redraw=1\x07{}", redraw(48usize)).as_bytes());
    for (cols, rows) in [(40, 7), (30, 6), (25, 9), (48, 8), (36, 5)] {
        model.resize(GridSize::new(cols, rows), CELL);
        // Zsh 5.9 returns to column zero, rewinds one physical row, then
        // erases to the end of the screen and repaints its editor buffer.
        model.write(format!("\r\r\x1b[A\x1b[0m\x1b[J{}", redraw(cols)).as_bytes());
        let expected = format!("{history}\n{}\n", redraw(cols).replace('\r', ""));
        assert_eq!(model.buffer_text(), expected);
    }
}

#[test]
fn resize_reflows_output_after_leaving_a_redrawable_prompt() {
    for end in ["\x1b]133;C\x07", "\x1b]133;D;0\x07", "\x1b]133;A\x07"] {
        let model = terminal(40, 6, 100);
        model.write(
            format!("\x1b]133;A;redraw=1\x07> ls\r\n{end}a long line whose tail must survive")
                .as_bytes(),
        );
        let original = model.buffer_text();
        model.resize(GridSize::new(20, 7), CELL);
        assert_eq!(model.buffer_text(), original);
    }
}

// ---------------------------------------------------------------------------
// Viewport offset
// ---------------------------------------------------------------------------

/// A model with enough history on four screen rows to scroll through.
fn terminal_with_history() -> (Terminal, usize) {
    let terminal = terminal(20, 4, 100);
    for index in 0..40 {
        terminal.write(format!("line {index}\r\n").as_bytes());
    }
    let history = terminal.snapshot().history_size();
    assert!(history >= 12, "the fixture needs room to scroll: {history}");
    (terminal, history)
}

#[test]
fn scroll_to_offset_moves_to_the_requested_offset_once() {
    let (terminal, _) = terminal_with_history();

    assert!(terminal.scroll_to_offset(7));
    assert_eq!(terminal.snapshot().display_offset(), 7);

    assert!(
        !terminal.scroll_to_offset(7),
        "an offset already showing is not a move"
    );
    assert_eq!(terminal.snapshot().display_offset(), 7);
}

#[test]
fn scroll_to_offset_clamps_past_the_history_size() {
    let (terminal, history) = terminal_with_history();

    assert!(terminal.scroll_to_offset(history + 25));
    let frame = terminal.snapshot();
    assert_eq!(frame.display_offset(), history);
    assert!(frame.is_scrolled_to_top());
}

#[test]
fn scroll_to_offset_zero_returns_to_the_bottom() {
    let (terminal, _) = terminal_with_history();

    assert!(terminal.scroll_to_offset(9));
    assert!(terminal.snapshot().is_scrolled_back());

    assert!(terminal.scroll_to_offset(0));
    let frame = terminal.snapshot();
    assert_eq!(frame.display_offset(), 0);
    assert!(frame.is_scrolled_to_bottom());

    assert!(
        !terminal.scroll_to_offset(0),
        "the bottom is already showing"
    );
}

#[test]
fn scroll_to_offset_does_not_accumulate_successive_targets() {
    let (terminal, _) = terminal_with_history();

    for target in [5, 8, 12, 6] {
        assert!(terminal.scroll_to_offset(target));
        assert_eq!(
            terminal.snapshot().display_offset(),
            target,
            "each target is absolute, not a delta from the previous one"
        );
    }
}
