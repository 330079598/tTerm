//! Soft reset, clear history and buffer export through the public model API.

use tterm_terminal::grid::{CellSize, GridPoint, GridSize};
use tterm_terminal::mode::Modes;
use tterm_terminal::selection::{SelectionKind, Side};
use tterm_terminal::terminal::{Config, Scroll, Terminal};

fn model(columns: usize, lines: usize) -> Terminal {
    Terminal::new(
        Config {
            scrollback: 100,
            ..Config::default()
        },
        GridSize::new(columns, lines),
        CellSize::new(8, 16),
    )
}

fn numbered(model: &Terminal, count: usize) {
    for index in 0..count {
        model.write(format!("line{index:02}\r\n").as_bytes());
    }
}

#[test]
fn soft_reset_leaves_the_alternate_screen() {
    let model = model(20, 4);
    model.write(b"normal\r\n");
    let before = model.buffer_text();
    model.write(b"\x1b[?1049h\x1b[Halternate");
    assert!(model.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(model.buffer_text(), "alternate\n");

    model.soft_reset();
    assert!(!model.modes().contains(Modes::ALT_SCREEN));
    assert_eq!(
        model.buffer_text(),
        before,
        "the normal screen is untouched"
    );
}

#[test]
fn soft_reset_turns_mouse_reporting_off() {
    let model = model(20, 4);
    model.write(b"\x1b[?1000h\x1b[?1002h\x1b[?1006h");
    assert!(model.is_mouse_reporting());

    model.soft_reset();
    let modes = model.modes();
    assert!(!modes.contains(Modes::MOUSE_REPORT_CLICK));
    assert!(!modes.contains(Modes::MOUSE_DRAG));
    assert!(!modes.contains(Modes::SGR_MOUSE));
    assert!(!model.is_mouse_reporting());
}

#[test]
fn soft_reset_shows_the_cursor_and_restores_the_ascii_charset() {
    let model = model(20, 4);
    model.write(b"\x1b[?25l");
    model.write(b"\x1b(0");
    model.write(b"x\r\n");
    assert!(!model.modes().contains(Modes::SHOW_CURSOR));
    let before = model.buffer_text();
    assert!(
        !before.contains('x'),
        "the line-drawing charset maps the letter"
    );

    model.soft_reset();
    assert!(model.modes().contains(Modes::SHOW_CURSOR));
    model.write(b"x\r\n");
    assert_eq!(model.buffer_text(), format!("{before}x\n"));
}

#[test]
fn soft_reset_keeps_the_scrollback_and_the_screen() {
    let model = model(20, 4);
    numbered(&model, 12);
    let before = model.buffer_text();
    let history = model.snapshot().history_size();
    assert!(history > 0);

    model.scroll(Scroll::Top);
    assert!(model.snapshot().display_offset() > 0);
    let cursor = model.snapshot().cursor().point;

    model.soft_reset();
    assert_eq!(model.buffer_text(), before);
    assert_eq!(model.snapshot().history_size(), history);
    assert_eq!(
        model.snapshot().cursor().point,
        cursor,
        "the cursor stays where the screen was left"
    );
    assert_eq!(
        model.snapshot().display_offset(),
        0,
        "the viewport returns to the newest output"
    );
}

#[test]
fn soft_reset_restores_the_full_scrolling_region() {
    let model = model(20, 4);
    model.write(b"\x1b[2;3r\x1b[3;1Ha\r\n");
    assert_eq!(
        model.snapshot().history_size(),
        0,
        "a linefeed inside a scrolling region adds no history"
    );

    model.soft_reset();
    model.write(b"\x1b[4;1Hb\r\n");
    assert!(
        model.snapshot().history_size() > 0,
        "the region reaches the bottom of the screen again"
    );
}

#[test]
fn clear_history_empties_the_terminal() {
    let model = model(20, 4);
    numbered(&model, 12);
    model.write(b"\x1b]133;A\x07$ cmd\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07");
    model.scroll(Scroll::Top);
    model.select(SelectionKind::Lines, GridPoint::new(0, 0), Side::Left);

    let before = model.snapshot();
    assert!(before.history_size() > 0);
    assert!(!before.command_marks().is_empty());
    assert!(before.selection().is_some());

    model.clear_history();

    let after = model.snapshot();
    assert_eq!(after.history_size(), 0);
    assert_eq!(after.display_offset(), 0);
    assert!(
        after
            .rows()
            .iter()
            .all(|row| row.cells().iter().all(|cell| cell.is_blank())),
        "the screen is erased as well"
    );
    assert!(after.command_marks().is_empty());
    assert!(after.selection().is_none());
    assert!(!model.has_selection());
    assert_ne!(
        after.scrollback_generation(),
        before.scrollback_generation()
    );
    assert_ne!(after.content_version(), before.content_version());
    assert_eq!(model.buffer_text(), "");
}

#[test]
fn buffer_text_of_an_empty_terminal_is_empty() {
    assert_eq!(model(20, 4).buffer_text(), "");
}

#[test]
fn buffer_text_joins_a_wrapped_row_without_a_newline() {
    let model = model(10, 4);
    model.write(b"abcdefghijklmno\r\n");
    assert_eq!(model.buffer_text(), "abcdefghijklmno\n");
}

#[test]
fn buffer_text_keeps_blanks_before_a_wrap_and_trims_the_line_end() {
    let model = model(10, 4);
    model.write(b"ab        cd   \r\n");
    assert_eq!(model.buffer_text(), "ab        cd\n");
}

#[test]
fn buffer_text_drops_trailing_blank_lines() {
    let model = model(10, 4);
    model.write(b"one\r\n\r\n\r\n");
    assert_eq!(model.buffer_text(), "one\n");
}

#[test]
fn buffer_text_includes_the_scrollback() {
    let model = model(10, 2);
    for index in 0..5 {
        model.write(format!("line{index}\r\n").as_bytes());
    }
    assert_eq!(model.buffer_text(), "line0\nline1\nline2\nline3\nline4\n");
}
