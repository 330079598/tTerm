//! Link hover, modifier click, underline and tooltip behaviour.
//!
//! The tests drive the same listeners the window does: every position is
//! computed from the frame the view actually prepared, so the expected cell
//! is the one a user would point at. The underline is checked against the
//! painted quads, which is the only place the view commits to pixels.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    AppContext as _, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, TestAppContext, VisualTestContext,
    point, px,
};
use tterm_terminal::terminal::Scroll;

use super::input_tests::Harness;
use super::link::{
    LINK_HINT_COMMAND, LINK_HINT_CONTROL, LINK_TOOLTIP_ID, LinkOpenHandler, VisibleLinkSpan,
};
use super::{PointerPolicy, TerminalViewConfig};

type Opened = Rc<RefCell<Vec<String>>>;

fn primary(is_cmd: bool) -> Modifiers {
    if is_cmd {
        Modifiers {
            platform: true,
            ..Modifiers::default()
        }
    } else {
        Modifiers {
            control: true,
            ..Modifiers::default()
        }
    }
}

/// Opens a view with the given link policy that records every opened URI.
fn open_view(
    cx: &mut TestAppContext,
    link_modifier_is_cmd: bool,
    link_open_hint: Option<SharedString>,
) -> (Harness, Opened) {
    let opened: Opened = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&opened);
    let handler: LinkOpenHandler = Rc::new(move |uri, _, _| sink.borrow_mut().push(uri));
    let harness = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            link_open: Some(handler),
            link_open_hint,
            pointer: PointerPolicy {
                link_modifier_is_cmd,
                ..PointerPolicy::default()
            },
            ..TerminalViewConfig::default()
        },
    );
    (harness, opened)
}

fn with_links(cx: &mut TestAppContext, link_modifier_is_cmd: bool) -> (Harness, Opened) {
    open_view(cx, link_modifier_is_cmd, None)
}

fn position(h: &Harness, cx: &mut TestAppContext, column: f32, row: f32) -> Point<Pixels> {
    h.view.read_with(cx, |view, _| {
        let origin = view.input_origin.expect("prepared origin");
        let metrics = view.geometry.expect("prepared metrics");
        point(
            origin.x + px(column * metrics.cell_width),
            origin.y + px(row * metrics.cell_height),
        )
    })
}

fn move_to(
    h: &Harness,
    cx: &mut TestAppContext,
    column: f32,
    row: f32,
    modifiers: Modifiers,
    pressed: Option<MouseButton>,
) {
    let position = position(h, cx, column, row);
    h.event(
        cx,
        MouseMoveEvent {
            position,
            pressed_button: pressed,
            modifiers,
        },
    );
}

fn down(h: &Harness, cx: &mut TestAppContext, column: f32, row: f32, modifiers: Modifiers) {
    let position = position(h, cx, column, row);
    h.event(
        cx,
        MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers,
            click_count: 1,
            ..Default::default()
        },
    );
}

fn up(h: &Harness, cx: &mut TestAppContext, column: f32, row: f32, modifiers: Modifiers) {
    let position = position(h, cx, column, row);
    h.event(
        cx,
        MouseUpEvent {
            position,
            button: MouseButton::Left,
            modifiers,
            click_count: 1,
        },
    );
}

fn click(h: &Harness, cx: &mut TestAppContext, column: f32, row: f32, modifiers: Modifiers) {
    down(h, cx, column, row, modifiers);
    up(h, cx, column, row, modifiers);
}

fn hovered_uri(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.view.read_with(cx, |view, _| {
        view.hovered_link().map(|link| link.uri.clone())
    })
}

fn visible_spans(h: &Harness, cx: &mut TestAppContext) -> Vec<VisibleLinkSpan> {
    h.view.read_with(cx, |view, _| {
        view.visible_link().map_or_else(Vec::new, |link| link.spans)
    })
}

fn opened_uris(opened: &Opened) -> Vec<String> {
    opened.borrow().clone()
}

/// Whether the painted frame has the link underline for one visible run.
fn has_underline(h: &Harness, cx: &mut TestAppContext, span: &VisibleLinkSpan) -> bool {
    let (origin, metrics) = h.view.read_with(cx, |view, _| {
        (
            view.input_origin.expect("prepared origin"),
            view.geometry.expect("prepared metrics"),
        )
    });
    let scale = metrics.scale_factor;
    let columns = span
        .end_col
        .saturating_sub(span.start_col)
        .saturating_add(1);
    let expected_x = (origin.x.as_f32() + span.start_col as f32 * metrics.cell_width) * scale;
    let expected_y =
        (origin.y.as_f32() + span.row as f32 * metrics.cell_height + metrics.cell_height - 2.0)
            * scale;
    let expected_width = columns as f32 * metrics.cell_width * scale;
    let quads = cx
        .update_window(h.window, |_, window, _| window.painted_quads())
        .expect("read the painted quads");
    quads.iter().any(|quad| {
        let bounds = quad.bounds;
        (bounds.origin.x.as_f32() - expected_x).abs() <= 0.51
            && (bounds.origin.y.as_f32() - expected_y).abs() <= 0.51
            && (bounds.size.width.as_f32() - expected_width).abs() <= 0.51
            && (bounds.size.height.as_f32() - scale).abs() <= 0.51
    })
}

fn tooltip_bounds(h: &Harness, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
    let mut visual = VisualTestContext::from_window(h.window, cx);
    visual.debug_bounds(LINK_TOOLTIP_ID)
}

fn tooltip_text(h: &Harness, cx: &mut TestAppContext) -> Option<String> {
    h.view.read_with(cx, |view, _| {
        view.link_tooltip_text().map(|text| text.to_string())
    })
}

const OSC8_PAGE: &[u8] = b"\x1b]8;;https://example.com/page\x1b\\click me\x1b]8;;\x1b\\";

#[gpui_kit::test]
fn hovering_an_osc8_link_underlines_it_and_shows_the_tooltip(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    h.output(cx, OSC8_PAGE);
    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    h.draw(cx);

    assert_eq!(
        hovered_uri(&h, cx).as_deref(),
        Some("https://example.com/page")
    );
    let spans = visible_spans(&h, cx);
    assert_eq!(
        spans,
        [VisibleLinkSpan {
            row: 0,
            start_col: 0,
            end_col: 7
        }],
        "the underline covers the whole label"
    );
    assert!(has_underline(&h, cx, &spans[0]));
    let text = tooltip_text(&h, cx).expect("the tooltip shows the hovered link");
    assert!(text.contains("https://example.com/page"), "{text}");
    assert!(text.contains(LINK_HINT_CONTROL), "{text}");
    let bounds = tooltip_bounds(&h, cx).expect("the tooltip is laid out");
    let grid = h
        .view
        .read_with(cx, |view, _| view.content_bounds())
        .expect("content");
    assert!(
        bounds.origin.y > grid.origin.y && bounds.origin.x >= grid.origin.x,
        "the tooltip sits inside the pane"
    );

    // Releasing the modifier drops the hover without another pointer move.
    h.event(
        cx,
        gpui_kit::ModifiersChangedEvent {
            modifiers: Modifiers::default(),
            capslock: Default::default(),
        },
    );
    h.draw(cx);
    assert_eq!(hovered_uri(&h, cx), None);
    assert!(!has_underline(&h, cx, &spans[0]));
    assert!(tooltip_bounds(&h, cx).is_none());
    assert!(opened_uris(&opened).is_empty());
}

#[gpui_kit::test]
fn an_auto_detected_url_hovers_only_with_the_primary_modifier(cx: &mut TestAppContext) {
    let (h, _opened) = with_links(cx, true);
    h.output(cx, b"https://example.com/docs");

    move_to(&h, cx, 4.1, 0.5, Modifiers::default(), None);
    assert_eq!(hovered_uri(&h, cx), None, "no modifier, no hover");

    move_to(&h, cx, 4.1, 0.5, primary(true), None);
    assert_eq!(
        hovered_uri(&h, cx).as_deref(),
        Some("https://example.com/docs")
    );

    // Modifier changes on the same cell re-resolve the hover.
    move_to(&h, cx, 4.1, 0.5, primary(false), None);
    assert_eq!(
        hovered_uri(&h, cx),
        None,
        "Control is not the link modifier"
    );
    move_to(&h, cx, 4.1, 0.5, primary(true), None);
    h.draw(cx);
    let text = tooltip_text(&h, cx).expect("the tooltip");
    assert!(text.contains(LINK_HINT_COMMAND), "{text}");
}

#[gpui_kit::test]
fn a_modifier_click_opens_osc8_and_auto_detected_links(cx: &mut TestAppContext) {
    for is_cmd in [false, true] {
        let (h, opened) = with_links(cx, is_cmd);
        h.output(
            cx,
            b"\x1b]8;;https://example.com/page\x1b\\click me\x1b]8;;\x1b\\\r\nhttps://example.com/docs",
        );
        click(&h, cx, 2.1, 0.5, primary(is_cmd));
        click(&h, cx, 2.1, 1.5, primary(is_cmd));
        assert_eq!(
            opened_uris(&opened),
            vec!["https://example.com/page", "https://example.com/docs"],
        );
        assert!(
            !h.terminal.has_selection(),
            "a link click must not start a selection, including the Control block one"
        );
        assert!(h.bytes.borrow().is_empty());
    }
}

#[gpui_kit::test]
fn dragging_off_a_link_cancels_the_click_without_a_selection(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    h.output(
        cx,
        b"\x1b]8;;https://example.com/page\x1b\\click me\x1b]8;;\x1b\\ tail",
    );
    down(&h, cx, 2.1, 0.5, primary(false));
    move_to(&h, cx, 12.1, 0.5, primary(false), Some(MouseButton::Left));
    up(&h, cx, 12.1, 0.5, primary(false));
    assert!(opened_uris(&opened).is_empty());
    assert!(!h.terminal.has_selection());
    assert!(h.bytes.borrow().is_empty());
}

#[gpui_kit::test]
fn a_release_on_another_link_does_not_open_the_pressed_one(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    h.output(
        cx,
        b"\x1b]8;;https://example.com/one\x1b\\one\x1b]8;;\x1b\\ \x1b]8;;https://example.com/two\x1b\\two\x1b]8;;\x1b\\",
    );
    down(&h, cx, 0.1, 0.5, primary(false));
    move_to(&h, cx, 4.1, 0.5, primary(false), Some(MouseButton::Left));
    up(&h, cx, 4.1, 0.5, primary(false));
    assert!(opened_uris(&opened).is_empty());
}

#[gpui_kit::test]
fn a_link_click_sends_nothing_to_a_mouse_reporting_program(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    let mut bytes = b"\x1b[?1000h\x1b[?1006h".to_vec();
    bytes.extend_from_slice(OSC8_PAGE);
    h.output(cx, &bytes);
    h.bytes.borrow_mut().clear();

    down(&h, cx, 2.1, 0.5, primary(false));
    move_to(&h, cx, 3.9, 0.5, primary(false), Some(MouseButton::Left));
    up(&h, cx, 3.9, 0.5, primary(false));
    assert!(
        h.bytes.borrow().is_empty(),
        "a link click must not send a press, a move or a release"
    );
    assert_eq!(opened_uris(&opened), vec!["https://example.com/page"]);
}

#[gpui_kit::test]
fn an_unsafe_osc8_uri_is_never_hovered_or_opened(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    h.output(
        cx,
        b"\x1b]8;;javascript:alert(1)\x1b\\click me\x1b]8;;\x1b\\\r\n\x1b]8;;file:///etc/passwd\x1b\\private\x1b]8;;\x1b\\",
    );
    for row in [0.5, 1.5] {
        move_to(&h, cx, 2.1, row, primary(false), None);
        h.draw(cx);
        assert_eq!(hovered_uri(&h, cx), None, "row {row}");
        click(&h, cx, 2.1, row, primary(false));
    }
    assert!(opened_uris(&opened).is_empty());
}

#[gpui_kit::test]
fn a_link_in_the_scrollback_hovers_and_opens(cx: &mut TestAppContext) {
    let (h, opened) = with_links(cx, false);
    let mut bytes = OSC8_PAGE.to_vec();
    bytes.extend_from_slice(b"\r\n");
    for index in 0..200 {
        bytes.extend_from_slice(format!("line-{index}\r\n").as_bytes());
    }
    h.output(cx, &bytes);
    h.terminal.scroll(Scroll::Top);
    h.update(cx, |view, _, cx| view.notify_output(cx));
    h.draw(cx);
    let offset = h.view.read_with(cx, |view, _| {
        view.last_frame
            .as_ref()
            .map(|frame| frame.snapshot.display_offset())
    });
    assert!(
        offset.is_some_and(|offset| offset > 0),
        "the view is scrolled back"
    );

    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    assert_eq!(
        hovered_uri(&h, cx).as_deref(),
        Some("https://example.com/page")
    );
    click(&h, cx, 2.1, 0.5, primary(false));
    assert_eq!(opened_uris(&opened), vec!["https://example.com/page"]);
}

#[gpui_kit::test]
fn a_wrapped_link_is_underlined_on_every_visible_row_it_covers(cx: &mut TestAppContext) {
    let (h, _opened) = with_links(cx, false);
    let columns = h.view.read_with(cx, |view, _| {
        view.grid_size().expect("a fitted grid").columns
    });
    let uri = format!("https://example.com/{}", "x".repeat(columns + 10));
    h.output(cx, uri.as_bytes());
    move_to(&h, cx, 0.1, 0.5, primary(false), None);
    h.draw(cx);

    let spans = visible_spans(&h, cx);
    assert_eq!(spans.len(), 2, "the URL wrapped onto two rows");
    assert_eq!(spans[0].row, 0);
    assert_eq!(spans[0].start_col, 0);
    assert_eq!(spans[0].end_col, columns - 1);
    assert_eq!(spans[1].row, 1);
    assert!(spans[1].end_col > 0);
    for span in &spans {
        assert!(
            has_underline(&h, cx, span),
            "row {} has its underline",
            span.row
        );
    }
}

#[gpui_kit::test]
fn leaving_the_pane_drops_the_hover(cx: &mut TestAppContext) {
    let (h, _opened) = with_links(cx, false);
    h.output(cx, OSC8_PAGE);
    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    assert!(hovered_uri(&h, cx).is_some());
    let position = position(&h, cx, -40.0, 0.5);
    h.event(
        cx,
        MouseExitEvent {
            position,
            pressed_button: None,
            modifiers: primary(false),
        },
    );
    assert_eq!(hovered_uri(&h, cx), None);
}

#[gpui_kit::test]
fn hiding_or_clearing_the_view_drops_the_hover(cx: &mut TestAppContext) {
    let (h, _opened) = with_links(cx, false);
    h.output(cx, OSC8_PAGE);
    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    assert!(hovered_uri(&h, cx).is_some());

    h.update(cx, |view, _, cx| view.set_visible(false, cx));
    assert_eq!(hovered_uri(&h, cx), None);

    h.update(cx, |view, _, cx| view.set_visible(true, cx));
    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    assert!(hovered_uri(&h, cx).is_some());

    h.update(cx, |view, _, cx| view.clear(cx));
    assert_eq!(hovered_uri(&h, cx), None);
}

#[gpui_kit::test]
fn the_tooltip_hint_can_be_configured_and_replaced_live(cx: &mut TestAppContext) {
    let configured = SharedString::from("Klick zum Öffnen");
    let (h, _opened) = open_view(cx, false, Some(configured.clone()));
    h.output(cx, OSC8_PAGE);
    move_to(&h, cx, 2.1, 0.5, primary(false), None);
    h.draw(cx);
    let text = tooltip_text(&h, cx).expect("the tooltip");
    assert!(text.contains(configured.as_ref()), "{text}");

    h.update(cx, |view, _, cx| {
        view.set_link_open_hint(SharedString::from("Click to open"), cx)
    });
    h.draw(cx);
    let text = tooltip_text(&h, cx).expect("the tooltip");
    assert!(text.contains("Click to open"), "{text}");
}

#[test]
fn a_long_uri_is_truncated_in_the_tooltip() {
    let uri = format!("https://example.com/{}", "x".repeat(200));
    let shortened = super::link::truncated_uri(&uri);
    assert_eq!(
        shortened.chars().count(),
        super::link::MAX_TOOLTIP_URI_CHARS + 1
    );
    assert!(shortened.ends_with('…'));
    let short = super::link::truncated_uri("https://a.test");
    assert_eq!(short.as_ref(), "https://a.test");
}

#[test]
fn a_visible_link_skips_rows_outside_the_viewport() {
    use tterm_terminal::grid::{CellSize, GridPoint, GridRange, GridSize};
    use tterm_terminal::link::{LinkKind, TerminalLink};
    use tterm_terminal::terminal::{Config, Terminal};

    let model = Terminal::new(
        Config::default(),
        GridSize::new(10, 3),
        CellSize::new(8, 16),
    );
    model.write(b"a\r\nb\r\nc");
    let snapshot = model.snapshot();
    let link = TerminalLink {
        range: GridRange::new(GridPoint::new(-2, 4), GridPoint::new(1, 2)),
        uri: "https://example.com".to_string(),
        kind: LinkKind::Url,
    };
    let visible = super::link::VisibleLink::new(&snapshot, &link);
    assert_eq!(
        visible.spans,
        [
            VisibleLinkSpan {
                row: 0,
                start_col: 0,
                end_col: 9
            },
            VisibleLinkSpan {
                row: 1,
                start_col: 0,
                end_col: 2
            },
        ],
        "a scrolled-back link starts at the first visible row"
    );
    assert_eq!(visible.row(1), visible.spans.get(1));
    assert!(visible.row(3).is_none());

    let above = TerminalLink {
        range: GridRange::new(GridPoint::new(-5, 0), GridPoint::new(-2, 2)),
        uri: "https://example.com".to_string(),
        kind: LinkKind::Url,
    };
    assert!(super::link::VisibleLink::new(&snapshot, &above).is_empty());
}
