//! Text input must agree with the cursor the user sees, including when a
//! program draws it and leaves the terminal cursor on a different line.

use super::input_tests::Harness;
use gpui_kit::{EntityInputHandler, TestAppContext, point, px};
use std::time::Duration;
use tterm_terminal::terminal::Scroll;

/// The candidate window can be queried both before and after marking text.
fn assert_cell(h: &Harness, cx: &mut TestAppContext, row: usize, column: usize) {
    h.update(cx, |view, window, cx| {
        let origin = view.input_origin.unwrap();
        let metrics = view.last_frame.as_ref().unwrap().metrics;
        let expected = point(
            origin.x + px((column - 1) as f32 * metrics.cell_width),
            origin.y + px((row - 1) as f32 * metrics.cell_height),
        );
        let bounds = view.last_bounds.unwrap();
        let candidate = view.bounds_for_range(0..0, bounds, window, cx).unwrap();
        assert_eq!(candidate.origin, expected);
        if view.is_composing() {
            assert_eq!(view.preedit.as_ref().unwrap().bounds.origin, expected);
        }
    });
}

fn compose(h: &Harness, cx: &mut TestAppContext) {
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "zhong", Some(5..5), window, cx);
    });
    h.draw(cx);
}

fn settle(h: &Harness, cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_millis(600));
    h.draw(cx);
}

#[gpui_kit::test]
fn a_drawn_cursor_tracks_repeated_commits_above_a_footer(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let bottom = h.update(cx, |view, _, _| view.grid_size().unwrap().screen_lines);
    let input = bottom - 4;
    h.output(cx, b"\x1b[?25l");
    for (index, text) in ["", "中", "中中", "中中中"].iter().enumerate() {
        let output =
            format!("\x1b[{input};1H> abc{text}\x1b[7m \x1b[27m\r\n\r\n  shortcuts\r\n\r\n");
        h.output(cx, output.as_bytes());
        settle(&h, cx);
        let column = 6 + 2 * index;
        assert_cell(&h, cx, input, column);
        compose(&h, cx);
        assert_cell(&h, cx, input, column);
        assert_eq!(&*h.bytes.borrow(), text.as_bytes());
        h.update(cx, |view, window, cx| {
            view.replace_text_in_range(None, "中", window, cx);
        });
    }
    assert_eq!(&*h.bytes.borrow(), "中中中中".as_bytes());
}

#[gpui_kit::test]
fn a_drawn_caret_handles_wide_text_and_repainting_on_the_alternate_screen(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(
        cx,
        "\x1b[?1049h\x1b[?25l\x1b[5;1H│ ❯ 中\x1b[7m文\x1b[0m字\x1b[9;1H".as_bytes(),
    );
    assert_cell(&h, cx, 5, 7);
    // The status bar changes without damaging the input row.
    h.output(cx, b"\x1b[8;1H\x1b[7m?\x1b[0m help\x1b[9;1H");
    settle(&h, cx);
    assert_cell(&h, cx, 5, 7);
    compose(&h, cx);
    h.output(
        cx,
        b"\x1b[5;1H\x1b[2K\x1b[6;1H> next\x1b[7m \x1b[0m\x1b[9;1H",
    );
    assert_cell(&h, cx, 5, 7);
    h.update(cx, |view, window, cx| view.unmark_text(window, cx));
    h.draw(cx);
    assert_cell(&h, cx, 6, 7);
    h.output(cx, b"\x1b[?1049l\x1b[?25h\x1b[3;2H");
    assert_cell(&h, cx, 3, 2);
}

#[gpui_kit::test]
fn isolated_color_and_block_carets_can_mark_the_middle_of_a_prompt(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    for caret in [
        "\x1b[48;2;120;220;180ma\x1b[0m",
        "\x1b[44m \x1b[0m",
        "▏",
        "█",
    ] {
        let bytes = format!("\x1b[?25l\x1b[4;1H› abc{caret}text\x1b[9;1H");
        h.output(cx, bytes.as_bytes());
        settle(&h, cx);
        assert_cell(&h, cx, 4, 6);
        compose(&h, cx);
        assert_cell(&h, cx, 4, 6);
        h.update(cx, |view, window, cx| view.unmark_text(window, cx));
    }
}

#[gpui_kit::test]
fn visible_cursor_wins_and_ambiguous_highlights_fall_back(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;1H> a\x1b[7m \x1b[0m\x1b[6;2H");
    assert_cell(&h, cx, 6, 2);
    h.output(cx, b"\x1b[?25l\x1b[4;1H> b\x1b[7m \x1b[0m\x1b[9;1H");
    assert_cell(&h, cx, 6, 2);
    settle(&h, cx);
    assert_cell(&h, cx, 9, 1);
    h.output(
        cx,
        "\x1b[2J\x1b[3;1H\x1b[7mselected\x1b[0m\x1b[4;1H> ████\x1b[9;1H".as_bytes(),
    );
    assert_cell(&h, cx, 9, 1);
}

#[gpui_kit::test]
fn a_highlight_in_scrollback_cannot_become_a_caret(cx: &mut TestAppContext) {
    let h = Harness::with_scrollback(cx, 100);
    let bottom = h.update(cx, |view, _, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, b"\x1b[?25l> \x1b[7m \x1b[0m");
    h.output(cx, &b"\r\n".repeat(bottom));
    h.update(cx, |view, _, cx| {
        view.terminal.scroll(Scroll::Delta(1));
        view.invalidate(cx);
    });
    settle(&h, cx);
    assert_cell(&h, cx, bottom, 1);
}

#[gpui_kit::test]
fn pending_output_places_the_first_preedit_before_the_next_draw(cx: &mut TestAppContext) {
    for output in [
        "\x1b[4;1H> abc\x1b[?25h",
        "\x1b[4;1H> abc\x1b[7m \x1b[27m\x1b[9;1H",
    ] {
        let h = Harness::new(cx);
        h.output(cx, b"\x1b[?25l\x1b[9;1H");
        settle(&h, cx);
        h.update(cx, |view, window, cx| {
            view.terminal.write(output.as_bytes());
            view.notify_output(cx);
            let element = view.last_bounds.unwrap();
            let origin = view.input_origin.unwrap();
            let metrics = view.last_frame.as_ref().unwrap().metrics;
            let expected = point(
                origin.x + px(5. * metrics.cell_width),
                origin.y + px(3. * metrics.cell_height),
            );
            let early = view.bounds_for_range(0..0, element, window, cx).unwrap();
            assert_eq!(early.origin, expected);
            view.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
        });
        h.draw(cx);
        assert_cell(&h, cx, 4, 6);
    }
}

#[gpui_kit::test]
fn the_first_mark_can_beat_both_the_output_notification_and_the_candidate_query(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[?25l\x1b[9;1H");
    settle(&h, cx);
    h.update(cx, |view, window, cx| {
        view.terminal.write(b"\x1b[4;6H\x1b[?25h");
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.notify_output(cx);
    });
    h.draw(cx);
    assert_cell(&h, cx, 4, 6);
}

#[gpui_kit::test]
fn a_blink_keeps_the_input_cell_only_while_the_prompt_matches(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[?25l\x1b[4;1H> abc\x1b[7m \x1b[0m\x1b[9;1H");
    settle(&h, cx);
    assert_cell(&h, cx, 4, 6);
    h.output(cx, b"\x1b[4;6H \x1b[9;1H");
    h.output(cx, b"\x1b[2;1Hworking\x1b[9;1H");
    compose(&h, cx);
    assert_cell(&h, cx, 4, 6);
    h.update(cx, |view, window, cx| view.unmark_text(window, cx));
    h.output(
        cx,
        b"\x1b[4;1H\x1b[2K\x1b[8;1H\x1b[7m?\x1b[0m help\x1b[9;1H",
    );
    assert_cell(&h, cx, 9, 1);
}
