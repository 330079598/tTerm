//! IME tests drive GPUI's public input-handler interface in a test window.

use super::composition::utf16_to_byte;
use super::font::SCROLLBAR_GUTTER;
use super::frame::PreparedFrame;
use super::ime::CandidateGeometry;
use super::input_tests::Harness;
use super::layout::TerminalPadding;
use super::style::hsla;
use gpui_kit::{
    AppContext, Bounds, EntityInputHandler, KeyDownEvent, KeyUpEvent, Keystroke, Pixels,
    ScaledPixels, TestAppContext, point, px, size,
};
use std::time::Duration;
use tterm_terminal::grid::GridPoint;
use tterm_terminal::selection::{SelectionKind, Side};
use tterm_terminal::terminal::Scroll;

fn key_down(key: &'static str, is_held: bool) -> KeyDownEvent {
    KeyDownEvent {
        keystroke: Keystroke::parse(key).expect("the key parses"),
        is_held,
        prefer_character_input: false,
    }
}

fn key_up(key: &'static str) -> KeyUpEvent {
    KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("the key parses"),
    }
}

/// Compares painted (scaled) bounds with logical bounds, allowing for the
/// device-pixel rounding `Window` applies while painting.
fn quad_close(actual: Bounds<ScaledPixels>, expected: Bounds<Pixels>, scale: f32) -> bool {
    let expected = expected.scale(scale);
    let close = |left: f32, right: f32| (left - right).abs() <= 1.0;
    close(actual.origin.x.as_f32(), expected.origin.x.as_f32())
        && close(actual.origin.y.as_f32(), expected.origin.y.as_f32())
        && close(actual.size.width.as_f32(), expected.size.width.as_f32())
        && close(actual.size.height.as_f32(), expected.size.height.as_f32())
}

/// Compares a painted (scaled) length with a logical one.
fn scaled_close(actual: ScaledPixels, expected: Pixels, scale: f32) -> bool {
    (actual.as_f32() - expected.as_f32() * scale).abs() <= 1.0
}

#[gpui_kit::test]
fn preedit_is_visible_without_writing_and_commit_writes_utf8_once(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "拼音😀", Some(2..4), window, cx)
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.marked_text_range(window, cx), Some(0..4));
        // The selected clause is the caret the platform should follow while
        // a composition is live; it no longer reports the start of the line.
        assert_eq!(
            view.selected_text_range(false, window, cx).unwrap().range,
            2..4
        );
        assert_eq!(
            view.text_for_range(0..100, &mut None, window, cx),
            Some(String::new())
        );
        let paint = view.preedit.as_ref().expect("prepared visible preedit");
        assert_eq!(paint.line.text.as_ref(), "拼音😀");
        assert!(paint.line.width() > px(0.));
    });
    assert!(h.bytes.borrow().is_empty());
    h.update(cx, |view, window, cx| {
        view.replace_text_in_range(None, "中文", window, cx)
    });
    h.draw(cx);
    assert_eq!(&*h.bytes.borrow(), "中文".as_bytes());
    assert!(h.view.read_with(cx, |view, _| view.preedit.is_none()));
}

#[gpui_kit::test]
fn composition_anchor_ignores_output_cursor_moves(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    let dummy = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
    });
    h.draw(cx);
    let before = h.update(cx, |view, window, cx| {
        view.bounds_for_range(0..0, dummy, window, cx).unwrap()
    });
    h.output(cx, b"\x1b[10;30Hnew output");
    let after = h.update(cx, |view, window, cx| {
        view.bounds_for_range(0..0, dummy, window, cx).unwrap()
    });
    assert_eq!(before, after);
    let offset = h.update(cx, |view, window, cx| {
        view.bounds_for_range(1..1, dummy, window, cx).unwrap()
    });
    assert!(offset.origin.x > before.origin.x);
    assert!(after.size.width > px(0.) && after.size.height > px(0.));
}

#[gpui_kit::test]
fn composing_keys_and_confirmation_enter_never_reach_the_shell(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    cx.simulate_keystrokes(h.window, "enter escape up");
    assert!(h.bytes.borrow().is_empty());
    h.update(cx, |view, window, cx| {
        view.replace_text_in_range(None, "你", window, cx)
    });
    h.event(
        cx,
        gpui_kit::KeyDownEvent {
            keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
            is_held: false,
            prefer_character_input: true,
        },
    );
    assert_eq!(&*h.bytes.borrow(), "你".as_bytes());
}

#[gpui_kit::test]
fn blur_and_hidden_views_clear_preedit(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.focus_changed(false, window, cx);
    });
    h.draw(cx);
    assert!(h.view.read_with(cx, |view, _| view.preedit.is_none()));
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "hao", None, window, cx);
        view.set_visible(false, cx);
    });
    assert!(h.view.read_with(cx, |view, _| !view.composition.active()));
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn blur_then_refocus_drops_the_marked_range_before_a_fresh_composition(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    h.update(cx, |_, window, _| assert!(window.is_window_active()));

    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.marked_text_range(window, cx), Some(0..2));
        assert!(view.preedit.is_some());
    });

    // Drive the window's real focus path instead of calling focus_changed
    // directly, so the view's focus subscriptions handle the blur and refocus
    // the way they do when the user leaves the window.
    h.update(cx, |_, window, cx| window.blur(cx));
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        assert_eq!(view.marked_text_range(window, cx), None);
        assert!(!view.composition.active());
        assert!(view.preedit.is_none());
    });
    assert!(h.bytes.borrow().is_empty());

    h.update(cx, |view, window, cx| {
        let handle = view.focus_handle();
        window.focus(&handle, cx);
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.focus_handle().is_focused(window));
        assert_eq!(view.marked_text_range(window, cx), None);
        assert!(view.preedit.is_none());
    });

    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "hao", None, window, cx);
        assert_eq!(view.marked_text_range(window, cx), Some(0..3));
        view.replace_text_in_range(None, "好", window, cx);
    });
    h.draw(cx);
    assert_eq!(&*h.bytes.borrow(), "好".as_bytes());
    h.update(cx, |view, window, cx| {
        assert_eq!(view.marked_text_range(window, cx), None);
        assert!(view.preedit.is_none());
    });
}

#[gpui_kit::test]
fn hidden_cursor_uses_last_visible_cell_only_during_transient_hide(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    let dummy = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    let visible = h.update(cx, |view, window, cx| {
        view.bounds_for_range(0..0, dummy, window, cx).unwrap()
    });
    h.output(cx, b"\x1b[?25l\x1b[10;20H");
    let transient = h.update(cx, |view, window, cx| {
        view.bounds_for_range(0..0, dummy, window, cx).unwrap()
    });
    assert_eq!(visible, transient);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    h.draw(cx);
    let hidden = h.update(cx, |view, window, cx| {
        view.bounds_for_range(0..0, dummy, window, cx).unwrap()
    });
    assert!(hidden.origin.y > visible.origin.y);
}

#[gpui_kit::test]
fn commit_is_not_bracketed_and_the_next_enter_still_executes(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[?2004h");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        // The Enter that confirms the candidate is consumed while composing.
        view.on_key_down(&key_down("enter", false), window, cx);
        view.replace_text_in_range(None, "你", window, cx);
    });
    // Its release belongs to that consumed press and must not reach the PTY.
    h.event(cx, key_up("enter"));
    assert_eq!(&*h.bytes.borrow(), "你".as_bytes());
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(&*h.bytes.borrow(), "你\r".as_bytes());
}

#[gpui_kit::test]
fn cancel_and_reset_remove_preedit_without_committing(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.unmark_text(window, cx);
        assert!(view.marked_text_range(window, cx).is_none());
        view.replace_and_mark_text_in_range(None, "hao", None, window, cx);
        view.clear(cx);
    });
    h.draw(cx);
    assert!(h.view.read_with(cx, |view, _| view.preedit.is_none()));
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn preedit_bounds_follow_grid_origin_scroll_and_font_metrics(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    h.draw(cx);
    let original = h
        .view
        .read_with(cx, |view, _| view.preedit.as_ref().unwrap().bounds);
    h.update(cx, |view, _, cx| {
        view.terminal
            .scroll(tterm_terminal::terminal::Scroll::Delta(1));
        let mut font = view.font.clone();
        font.size *= 2.;
        view.set_font(font, cx);
    });
    h.draw(cx);
    let changed = h
        .view
        .read_with(cx, |view, _| view.preedit.as_ref().unwrap().bounds);
    assert!(changed.size.height > original.size.height);
    assert!(changed.size.width > original.size.width);
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn mouse_candidate_commit_does_not_consume_the_next_enter(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.replace_text_in_range(None, "你", window, cx);
    });
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(&*h.bytes.borrow(), "你\r".as_bytes());
}

#[gpui_kit::test]
fn utf16_candidate_offsets_use_the_shaped_preedit_without_exposing_scrollback(
    cx: &mut TestAppContext,
) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[?1049h\x1b[4;8H\x1b[?25l");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "😀a", Some(2..2), window, cx)
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        let element = Bounds::new(point(px(100.), px(50.)), size(px(800.), px(600.)));
        let zero = view.bounds_for_range(0..0, element, window, cx).unwrap();
        let after_emoji = view.bounds_for_range(2..2, element, window, cx).unwrap();
        let preedit = view.preedit.as_ref().unwrap();
        assert_eq!(
            after_emoji.origin.x - zero.origin.x,
            preedit.line.x_for_index(4)
        );
        assert_eq!(view.marked_text_range(window, cx), Some(0..3));
        assert_eq!(
            view.selected_text_range(false, window, cx).unwrap().range,
            2..2
        );
        assert_eq!(
            view.text_for_range(0..500, &mut None, window, cx),
            Some(String::new())
        );
    });
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn preedit_paints_background_and_underline_at_the_candidate_anchor(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx)
    });
    h.draw(cx);
    cx.update_window(h.window, |_, window, _| {
        let underlines = window.painted_underlines();
        assert_eq!(underlines.len(), 1);
        assert!(underlines[0].bounds.size.width.as_f32() > 0.);
        assert!(underlines[0].thickness.as_f32() > 0.);
        assert!(window.painted_quads().len() >= 2);
    })
    .unwrap();
}

#[gpui_kit::test]
fn candidate_coordinates_include_element_origin_and_resize(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    let bounds = Bounds::new(point(px(70.), px(40.)), size(px(400.), px(200.)));
    h.update(cx, |view, window, cx| {
        view.prepare(bounds, window, cx);
        let caret = view.bounds_for_range(0..0, bounds, window, cx).unwrap();
        let metrics = view.geometry.unwrap();
        assert_eq!(
            caret.origin,
            point(
                px(70. + 4. * metrics.cell_width),
                px(40. + 2. * metrics.cell_height)
            )
        );
        assert_eq!(
            caret.size,
            size(px(metrics.cell_width), px(metrics.cell_height))
        );
        let smaller = Bounds::new(bounds.origin, size(px(120.), px(80.)));
        view.prepare(smaller, window, cx);
        let resized = view.bounds_for_range(0..0, smaller, window, cx).unwrap();
        assert!(resized.origin.x >= smaller.origin.x && resized.origin.y >= smaller.origin.y);
        assert!(resized.origin.y < smaller.origin.y + smaller.size.height);
    });
}

#[gpui_kit::test]
fn scrolling_history_moves_the_preedit_anchor_with_its_grid_row(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let rows = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, &b"history\r\n".repeat(rows + 5));
    h.output(cx, b"\x1b[2;3H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    h.draw(cx);
    let (before, before_origin) = h.view.read_with(cx, |view, _| {
        (
            view.preedit.as_ref().unwrap().bounds,
            view.input_origin.unwrap(),
        )
    });
    h.update(cx, |view, _, cx| {
        view.terminal
            .scroll(tterm_terminal::terminal::Scroll::Delta(1));
        view.invalidate(cx);
    });
    h.draw(cx);
    let (after, height, after_origin) = h.view.read_with(cx, |view, _| {
        (
            view.preedit.as_ref().unwrap().bounds,
            view.geometry.unwrap().cell_height,
            view.input_origin.unwrap(),
        )
    });
    assert_eq!(
        (after.origin.y - after_origin.y) - (before.origin.y - before_origin.y),
        px(height)
    );
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn unchanged_candidate_geometry_does_not_request_platform_updates(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[3;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    h.draw(cx);
    let updates = h
        .view
        .read_with(cx, |view, _| view.stats().ime_geometry_updates);
    for _ in 0..3 {
        h.output(cx, b"\x1b[10;30Houtput");
    }
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        updates
    );
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "nihao", None, window, cx)
    });
    h.draw(cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        updates + 1
    );
    h.draw(cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        updates + 1
    );
    h.update(cx, |view, window, cx| view.unmark_text(window, cx));
    h.draw(cx);
    let resting = h
        .view
        .read_with(cx, |view, _| view.stats().ime_geometry_updates);
    h.output(cx, b"\x1b[11;30H");
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        resting + 1
    );
    h.output(cx, b"\x1b[11;30H");
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        resting + 1
    );
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn empty_commit_cancels_the_composition_without_touching_selection_or_scroll(
    cx: &mut TestAppContext,
) {
    let h = Harness::with_scrollback(cx, 200);
    let rows = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, &b"history line\r\n".repeat(rows + 6));
    h.terminal
        .select(SelectionKind::Simple, GridPoint::new(0, 0), Side::Left);
    h.terminal
        .extend_selection(GridPoint::new(0, 6), Side::Right);
    h.update(cx, |view, _, cx| {
        view.terminal.scroll(Scroll::Delta(2));
        view.invalidate(cx);
    });
    h.draw(cx);
    let offset = h.terminal.snapshot().display_offset();
    assert!(offset > 0, "the test needs a scrolled viewport");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        // Windows and Linux end or cancel a composition with an empty commit.
        view.replace_text_in_range(None, "", window, cx);
    });
    h.draw(cx);
    assert!(h.terminal.has_selection(), "cancel keeps the selection");
    assert_eq!(
        h.terminal.snapshot().display_offset(),
        offset,
        "cancel keeps the scroll position"
    );
    assert!(h.bytes.borrow().is_empty(), "cancel writes nothing");
    h.view.read_with(cx, |view, _| {
        assert!(!view.is_composing());
        assert!(view.preedit.is_none());
    });
}

#[gpui_kit::test]
fn committed_newlines_are_normalized_to_carriage_returns(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.replace_text_in_range(None, "one\ntwo\r\nthree\r", window, cx);
    });
    assert_eq!(
        h.bytes.borrow().as_slice(),
        b"one\rtwo\rthree\r",
        "LF and CRLF become the terminal's CR line ending"
    );
    h.draw(cx);
    assert!(h.view.read_with(cx, |view, _| view.preedit.is_none()));
}

#[gpui_kit::test]
fn candidate_ranges_follow_the_selected_clause_and_its_shaped_width(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[2;4H");
    let dummy = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
    h.update(cx, |view, window, cx| {
        assert_eq!(
            view.selected_text_range(false, window, cx).unwrap().range,
            0..0,
            "an idle view reports the line start"
        );
        view.replace_and_mark_text_in_range(None, "拼音abc", Some(1..3), window, cx);
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        let range = view.selected_text_range(false, window, cx).unwrap().range;
        assert_eq!(range, 1..3);
        let zero = view.bounds_for_range(0..0, dummy, window, cx).unwrap();
        let clause = view
            .bounds_for_range(range.clone(), dummy, window, cx)
            .unwrap();
        let preedit = view.preedit.as_ref().expect("the preedit is painted");
        let start = utf16_to_byte(&view.composition.text, range.start);
        let end = utf16_to_byte(&view.composition.text, range.end);
        let start_x = preedit.line.x_for_index(start);
        let end_x = preedit.line.x_for_index(end);
        assert!((clause.origin.x - zero.origin.x - start_x).abs() < px(0.01));
        assert!((clause.size.width - (end_x - start_x).max(px(1.))).abs() < px(0.01));
        assert!(clause.size.width > px(0.), "a multi-char clause has width");
        let metrics = view.geometry.expect("the grid measured");
        assert_eq!(clause.size.height, preedit.bounds.size.height);
        assert_eq!(zero.size.width, px(metrics.cell_width));
        assert_eq!(zero.size.height, preedit.bounds.size.height);
    });
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn moving_the_caret_inside_the_preedit_invalidates_candidate_geometry(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[2;4H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "nihao", Some(2..2), window, cx)
    });
    h.draw(cx);
    let before = h
        .view
        .read_with(cx, |view, _| view.stats().ime_geometry_updates);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "nihao", Some(4..4), window, cx)
    });
    h.draw(cx);
    let after = h
        .view
        .read_with(cx, |view, _| view.stats().ime_geometry_updates);
    assert_eq!(after, before + 1, "the platform gets the new caret");
    h.draw(cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.stats().ime_geometry_updates),
        after,
        "an unchanged clause does not ask again"
    );
}

#[gpui_kit::test]
fn preedit_paints_an_opaque_clause_and_caret_clamped_inside_the_content(cx: &mut TestAppContext) {
    let h = Harness::with_scrollback(cx, 200);
    let rows = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, &b"history\r\n".repeat(rows + 12));
    h.update(cx, |view, _, cx| {
        view.set_padding(TerminalPadding::new(12, 14, 8), cx);
        let mut palette = view.palette.clone();
        palette.background = palette.background.with_alpha(64);
        view.set_palette(palette, cx);
    });
    h.draw(cx);
    let columns = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().columns);
    h.output(
        cx,
        format!("\x1b[1;{}H", columns.saturating_sub(1)).as_bytes(),
    );
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "nihao selected", Some(2..6), window, cx)
    });
    h.draw(cx);
    let (content, clip, bounds, caret, background, selection, cursor, scale, clause_rect) = h
        .update(cx, |view, window, _| {
            let content = view.content_bounds().expect("the content rect");
            let preedit = view.preedit.as_ref().expect("the preedit is painted");
            let selection = preedit.selected_bytes.clone();
            let start_x = preedit.line.x_for_index(selection.start);
            let end_x = preedit.line.x_for_index(selection.end);
            let clause_rect = Bounds::new(
                point(preedit.bounds.origin.x + start_x, preedit.bounds.origin.y),
                size((end_x - start_x).max(px(1.)), preedit.bounds.size.height),
            );
            (
                content,
                preedit.clip_bounds,
                preedit.bounds,
                preedit.caret_bounds(),
                preedit.background,
                selection,
                view.palette.cursor,
                window.scale_factor(),
                clause_rect,
            )
        });
    assert_eq!(background.a, 1.0, "the preedit box is opaque");
    assert!(selection.start < selection.end);
    assert_eq!(clip.origin, content.origin);
    assert_eq!(clip.right(), content.right() - px(SCROLLBAR_GUTTER));
    assert!(bounds.origin.x >= content.origin.x);
    assert!(
        bounds.right() <= content.right() + px(0.01),
        "the preedit is clamped inside the content"
    );
    assert!(
        (bounds.right() - content.right()).abs() <= px(1.),
        "a long preedit at the right edge reaches the content edge"
    );
    assert_eq!(caret.size.height, bounds.size.height);
    assert!(caret.origin.x >= content.origin.x);
    assert!(caret.right() <= content.right() + px(0.01));

    let (quads, underlines) = h.update(cx, |_, window, _| {
        (window.painted_quads(), window.painted_underlines())
    });
    let box_quad = quads
        .iter()
        .find(|quad| quad_close(quad.bounds, bounds, scale))
        .expect("the preedit paints its own box");
    let box_color = box_quad
        .background
        .as_solid()
        .expect("a solid preedit background");
    assert_eq!(box_color.a, 1.0, "a translucent theme cannot bleed through");
    let mask = box_quad.content_mask.bounds;
    assert!(scaled_close(mask.origin.x, clip.origin.x, scale));
    assert!(scaled_close(mask.origin.y, clip.origin.y, scale));
    assert!(scaled_close(mask.right(), clip.right(), scale));
    assert!(scaled_close(mask.bottom(), clip.bottom(), scale));

    let caret_quad = quads
        .iter()
        .find(|quad| quad_close(quad.bounds, caret, scale))
        .expect("the preedit paints its caret");
    assert_eq!(caret_quad.background.as_solid(), Some(hsla(cursor)));

    let clause_quad = quads
        .iter()
        .find(|quad| {
            quad_close(quad.bounds, clause_rect, scale)
                && quad
                    .background
                    .as_solid()
                    .is_some_and(|color| color.a == 1.0 && color != box_color)
        })
        .expect("the selected clause paints a highlight");
    assert!(quad_close(clause_quad.bounds, clause_rect, scale));

    assert!(
        underlines
            .iter()
            .any(|underline| scaled_close(underline.thickness, px(2.), scale)),
        "the selected clause has a thicker underline"
    );
    assert!(
        underlines
            .iter()
            .any(|underline| scaled_close(underline.thickness, px(1.), scale)),
        "the rest of the preedit keeps the plain underline"
    );
}

#[gpui_kit::test]
fn an_anchor_scrolled_off_screen_hides_the_preedit_but_keeps_the_candidate_rect(
    cx: &mut TestAppContext,
) {
    let h = Harness::with_scrollback(cx, 200);
    let rows = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, &b"history\r\n".repeat(rows + 8));
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    h.draw(cx);
    let (before, anchor_line, scale) = h.update(cx, |view, window, _| {
        let preedit = view.preedit.as_ref().expect("the preedit is painted");
        (
            preedit.bounds,
            view.composition.anchor.expect("a composition anchor").line,
            window.scale_factor(),
        )
    });
    assert!(h.view.read_with(cx, |view, _| {
        view.last_frame
            .as_ref()
            .unwrap()
            .snapshot
            .screen_row(anchor_line)
            .is_some()
    }));
    h.update(cx, |view, _, cx| {
        view.terminal.scroll(Scroll::Delta(1));
        view.invalidate(cx);
    });
    h.draw(cx);
    let (hidden, clamped, origin, metrics) = h.update(cx, |view, window, cx| {
        let frame = view.last_frame.as_ref().unwrap();
        assert!(frame.snapshot.screen_row(anchor_line).is_none());
        let dummy = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
        (
            view.preedit.is_none(),
            view.bounds_for_range(0..0, dummy, window, cx).unwrap(),
            view.input_origin.expect("the grid origin"),
            view.geometry.expect("the grid measured"),
        )
    });
    assert!(hidden, "the overlay must not move to a clamped history row");
    assert_eq!(
        clamped.origin.y,
        origin.y + px((rows - 1) as f32 * metrics.cell_height),
        "the platform still gets an on-screen candidate rectangle"
    );
    assert_eq!(
        clamped.size,
        size(px(metrics.cell_width), px(metrics.cell_height))
    );
    let stale = Bounds::new(point(before.origin.x, clamped.origin.y), before.size);
    let quads = h.update(cx, |_, window, _| window.painted_quads());
    assert!(
        !quads
            .iter()
            .any(|quad| quad_close(quad.bounds, stale, scale)),
        "no preedit box is painted on the unrelated row"
    );
    h.update(cx, |view, _, cx| {
        view.terminal.scroll(Scroll::Delta(-1));
        view.invalidate(cx);
    });
    h.draw(cx);
    assert_eq!(
        h.view
            .read_with(cx, |view, _| view.preedit.as_ref().unwrap().bounds),
        before,
        "scrolling back reveals the same overlay"
    );
}

#[gpui_kit::test]
fn padding_offsets_the_preedit_and_the_candidate_rect_once(cx: &mut TestAppContext) {
    let h = Harness::with_padding(cx, TerminalPadding::new(10, 12, 6));
    h.output(cx, b"\x1b[1;5H");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx)
    });
    h.draw(cx);
    h.update(cx, |view, window, cx| {
        let element = view.last_bounds.expect("the element laid out");
        let content = view.content_bounds().expect("the content rect");
        let preedit = view.preedit.as_ref().expect("the preedit").bounds;
        let metrics = view.geometry.expect("the grid measured");
        let caret = view
            .bounds_for_range(0..0, element, window, cx)
            .expect("the caret rect");
        assert_eq!(content.origin.x, element.origin.x + px(10.));
        assert_eq!(content.right(), element.right() - px(12.));
        assert_eq!(content.origin.y, element.origin.y);
        assert_eq!(content.bottom(), element.bottom() - px(6.));
        assert_eq!(
            preedit.origin.x - content.origin.x,
            px(4. * metrics.cell_width),
            "the preedit starts at its column, not at the element edge"
        );
        assert_eq!(preedit.origin.y, content.origin.y);
        assert_eq!(caret.origin, preedit.origin);
        assert_eq!(
            caret.size,
            size(px(metrics.cell_width), px(metrics.cell_height))
        );
    });
    assert!(h.bytes.borrow().is_empty());
}

#[test]
fn candidate_geometry_equality_tracks_scale_selection_and_origin() {
    let base = CandidateGeometry {
        bounds: Bounds::new(point(px(8.), px(16.)), size(px(8.), px(16.))),
        preedit_width: px(32.),
        scale_factor: 2.0,
        selected: 1..1,
        origin: point(px(8.), px(16.)),
    };
    let mut scaled = base.clone();
    scaled.scale_factor = 2.5;
    assert_ne!(base, scaled, "a fractional scale must refresh the platform");
    let mut clause = base.clone();
    clause.selected = 2..2;
    assert_ne!(base, clause, "a moved caret must refresh the platform");
    let mut moved = base.clone();
    moved.origin = point(px(4.), px(16.));
    assert_ne!(base, moved, "a clamped preedit must refresh the platform");
    let mut wider = base.clone();
    wider.preedit_width = px(40.);
    assert_ne!(base, wider);
    assert_eq!(base, base.clone());
}

#[gpui_kit::test]
fn a_missing_confirmation_key_up_does_not_swallow_the_next_enter(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.on_key_down(&key_down("enter", false), window, cx);
        view.replace_text_in_range(None, "你", window, cx);
    });
    // The confirming Enter's release never arrives. The next real press must
    // still reach the shell, exactly once.
    h.event(cx, key_down("enter", false));
    assert_eq!(&*h.bytes.borrow(), "你\r".as_bytes());
    h.event(cx, key_up("enter"));
    assert_eq!(&*h.bytes.borrow(), "你\r".as_bytes());
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(&*h.bytes.borrow(), "你\r\r".as_bytes());
}

#[gpui_kit::test]
fn auto_repeat_of_the_confirming_enter_is_swallowed_once(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.on_key_down(&key_down("enter", false), window, cx);
        view.replace_text_in_range(None, "你", window, cx);
    });
    h.event(cx, key_down("enter", true));
    assert_eq!(
        &*h.bytes.borrow(),
        "你".as_bytes(),
        "repeat is the same press"
    );
    h.event(cx, key_up("enter"));
    assert_eq!(&*h.bytes.borrow(), "你".as_bytes());
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(&*h.bytes.borrow(), "你\r".as_bytes());
}

#[gpui_kit::test]
fn a_cursor_scrolled_off_screen_does_not_replace_the_last_visible_anchor(cx: &mut TestAppContext) {
    let h = Harness::with_scrollback(cx, 200);
    let rows = h
        .view
        .read_with(cx, |view, _| view.grid_size().unwrap().screen_lines);
    h.output(cx, &b"history\r\n".repeat(rows + 8));
    let visible = h
        .view
        .read_with(cx, |view, _| view.composition.last_visible);
    assert!(visible.is_some());
    h.update(cx, |view, _, cx| {
        view.terminal.scroll(Scroll::Delta(1));
        view.invalidate(cx);
    });
    h.draw(cx);
    h.view.read_with(cx, |view, _| {
        let frame = view.last_frame.as_ref().unwrap();
        assert!(
            frame
                .snapshot
                .screen_row(frame.snapshot.cursor().point.line)
                .is_none()
        );
        assert_eq!(
            view.composition.last_visible, visible,
            "an off-screen cursor must not become the fallback anchor"
        );
    });
}

#[gpui_kit::test]
fn a_long_cursor_hide_needs_no_new_timer_after_refocus(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.output(cx, b"\x1b[?25l");
    h.view.read_with(cx, |view, _| {
        assert!(view.composition.hidden_since.is_some());
        assert!(view.ime_hide_task.is_some(), "a fresh hide arms one timer");
    });
    cx.executor().advance_clock(Duration::from_millis(600));
    h.draw(cx);
    h.view.read_with(cx, |view, _| {
        assert!(view.ime_hide_task.is_none(), "the hide outlived the timer");
    });
    h.update(cx, |view, window, cx| view.focus_changed(true, window, cx));
    h.draw(cx);
    h.view.read_with(cx, |view, _| {
        assert!(
            view.ime_hide_task.is_none(),
            "refocusing after a long hide must not arm a redundant timer"
        );
    });
    h.output(cx, b"\x1b[?25h");
    h.output(cx, b"\x1b[?25l");
    h.view.read_with(cx, |view, _| {
        assert!(
            view.ime_hide_task.is_some(),
            "a new hide still arms its own timer"
        );
    });
}

#[gpui_kit::test]
fn is_composing_and_cancel_composition_clear_the_pending_confirmation(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.view
        .read_with(cx, |view, _| assert!(!view.is_composing()));
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", Some(1..1), window, cx);
        assert!(view.is_composing());
        view.cancel_composition(window, cx);
        assert!(!view.is_composing());
        assert!(!view.ime_confirm);
        assert!(view.marked_text_range(window, cx).is_none());
        assert!(view.preedit.is_none());
        assert_eq!(
            view.selected_text_range(false, window, cx).unwrap().range,
            0..0
        );
    });
    h.draw(cx);
    assert!(h.bytes.borrow().is_empty());
    // Cancelling while idle is a no-op, and the view keeps encoding input.
    h.update(cx, |view, window, cx| view.cancel_composition(window, cx));
    cx.simulate_keystrokes(h.window, "a");
    assert_eq!(&*h.bytes.borrow(), b"a");
    h.bytes.borrow_mut().clear();
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", None, window, cx);
        view.on_key_down(&key_down("enter", false), window, cx);
        assert!(view.ime_confirm);
        view.cancel_composition(window, cx);
        assert!(!view.ime_confirm);
    });
    cx.simulate_keystrokes(h.window, "enter");
    assert_eq!(
        &*h.bytes.borrow(),
        b"\r",
        "the pending Enter is dropped too"
    );
}

#[gpui_kit::test]
fn text_input_is_enabled_by_default_while_the_view_is_visible(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        assert!(view.visible);
        assert!(view.text_input_enabled());
        assert!(view.accepts_text_input(window, cx));
    });
}

#[gpui_kit::test]
fn disabling_text_input_cancels_the_preedit_and_ignores_ime_commits(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    // A hidden cursor arms the composition hide timer, which disabling must drop.
    h.output(cx, b"\x1b[?25l");
    h.update(cx, |view, window, cx| {
        view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
        assert!(view.is_composing());
        assert!(view.ime_hide_task.is_some());
        view.ime_confirm = true;
        view.set_text_input_enabled(false, cx);
        assert!(!view.text_input_enabled());
        assert!(!view.accepts_text_input(window, cx));
        assert!(
            view.visible,
            "the view stays visible while input is disabled"
        );
        assert!(!view.is_composing());
        assert!(view.preedit.is_none());
        assert!(!view.ime_confirm);
        assert!(view.ime_hide_task.is_none());
        assert_eq!(view.marked_text_range(window, cx), None);

        view.replace_text_in_range(None, "你", window, cx);
        view.replace_and_mark_text_in_range(None, "hao", Some(3..3), window, cx);
        assert!(!view.is_composing());
        assert!(view.preedit.is_none());
        assert_eq!(view.marked_text_range(window, cx), None);
    });
    h.draw(cx);
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn re_enabling_text_input_accepts_preedit_and_commits_again(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.set_text_input_enabled(false, cx);
        assert!(!view.accepts_text_input(window, cx));
        view.set_text_input_enabled(true, cx);
        assert!(view.text_input_enabled());
        assert!(view.accepts_text_input(window, cx));
        view.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
        assert!(view.is_composing());
        view.replace_text_in_range(None, "你", window, cx);
        assert!(!view.is_composing());
    });
    assert_eq!(&*h.bytes.borrow(), "你".as_bytes());
}

#[gpui_kit::test]
fn disabling_text_input_stops_blinking_and_hides_the_cursor(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    cx.update_window(h.window, |_, window, cx| {
        window.activate_window();
        let focus = h.view.read(cx).focus_handle();
        window.focus(&focus, cx);
    })
    .expect("activate the terminal test window");
    cx.run_until_parked();
    h.output(cx, b"\x1b[1 q");
    assert!(h.view.read_with(cx, |view, _| view.is_blinking()));

    h.update(cx, |view, _, cx| {
        view.set_text_input_enabled(false, cx);
        assert!(
            !view.is_blinking(),
            "disabling text input stops the blink timer immediately"
        );
    });

    let frame = h.update(cx, |view, window, cx| {
        let bounds = view.last_bounds.expect("the harness laid out a frame");
        view.prepare(bounds, window, cx)
    });
    match frame {
        PreparedFrame::Full { cursor, .. } => {
            assert!(cursor.is_none(), "a disabled pane draws no cursor");
        }
        PreparedFrame::Empty { .. } => panic!("a visible pane prepares a full frame"),
    }
}

#[gpui_kit::test]
fn re_enabling_text_input_restores_the_cursor(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.update(cx, |view, window, cx| {
        view.set_text_input_enabled(false, cx);
        let bounds = view.last_bounds.expect("the harness laid out a frame");
        match view.prepare(bounds, window, cx) {
            PreparedFrame::Full { cursor, .. } => assert!(cursor.is_none()),
            PreparedFrame::Empty { .. } => panic!("a visible pane prepares a full frame"),
        }

        view.set_text_input_enabled(true, cx);
        match view.prepare(bounds, window, cx) {
            PreparedFrame::Full { cursor, .. } => {
                assert!(
                    cursor.is_some(),
                    "re-enabling text input restores the cursor"
                );
            }
            PreparedFrame::Empty { .. } => panic!("a visible pane prepares a full frame"),
        }
    });
}
