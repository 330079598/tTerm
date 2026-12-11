//! Behaviour tests for the drawing element.
//!
//! They use GPUI's deterministic test app, so they need no display server.
//! The important properties are user-visible: a hidden view does not ask for
//! frames, an idle unfocused view schedules none, and the blink timer stops
//! when the window loses focus.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext, Bounds, Entity, TestAppContext, WindowBounds, WindowOptions, point, px, size,
};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::{Config, Scroll, Terminal};

use super::layout::TerminalPadding;
use super::{TerminalView, TerminalViewConfig};

fn terminal() -> Arc<Terminal> {
    Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ))
}

fn open_window(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, Entity<TerminalView>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(800.0), px(600.0)),
        };
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| cx.new(|cx| TerminalView::new(cx, terminal(), TerminalViewConfig::default())),
        )
        .expect("open the terminal test window")
    })
}

#[gpui_kit::test]
fn a_hidden_view_suppresses_output_frames(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let view = cx
        .update(|cx| cx.new(|cx| TerminalView::new(cx, terminal(), TerminalViewConfig::default())));

    view.update(cx, |view, cx| view.set_visible(false, cx));
    for _ in 0..100 {
        view.update(cx, |view, cx| view.notify_output(cx));
    }
    view.read_with(cx, |view, _| {
        let stats = view.stats();
        assert_eq!(stats.output_notifications, 100);
        assert_eq!(stats.suppressed_notifications, 100);
        assert_eq!(stats.redraw_requests, 0);
        assert_eq!(stats.snapshots, 0);
        assert!(!view.is_visible());
    });

    view.update(cx, |view, cx| view.set_visible(true, cx));
    view.read_with(cx, |view, _| {
        assert_eq!(view.stats().redraw_requests, 1);
        assert!(view.is_visible());
    });
}

#[gpui_kit::test]
fn a_visible_view_requests_one_frame_per_output_batch(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let view = cx
        .update(|cx| cx.new(|cx| TerminalView::new(cx, terminal(), TerminalViewConfig::default())));
    for _ in 0..10 {
        view.update(cx, |view, cx| view.notify_output(cx));
    }
    view.read_with(cx, |view, _| {
        assert_eq!(view.stats().output_notifications, 10);
        assert_eq!(view.stats().redraw_requests, 10);
        assert_eq!(view.stats().suppressed_notifications, 0);
    });
}

#[gpui_kit::test]
fn an_idle_unfocused_window_draws_no_frames(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.blur(cx);
        window.render_frame(cx);
    })
    .expect("render the first frame");

    let frames_after_render = view.read_with(cx, |view, _| view.stats().frames);
    assert!(frames_after_render >= 1);

    cx.executor().advance_clock(Duration::from_secs(10));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render after the idle wait");

    // The idle wait itself must not have produced a frame. The explicit
    // render above adds exactly one, which is why this is compared to the
    // count taken before the wait plus one.
    let frames_after_wait = view.read_with(cx, |view, _| view.stats().frames);
    assert_eq!(frames_after_wait, frames_after_render + 1);
}

#[gpui_kit::test]
fn the_blink_timer_stops_when_the_view_is_hidden(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let view = cx
        .update(|cx| cx.new(|cx| TerminalView::new(cx, terminal(), TerminalViewConfig::default())));

    // The window in this test is not active, so the normal prepare path
    // would (correctly) keep the timer off. Start it directly to exercise
    // the timer and the hidden-view cancellation.
    view.update(cx, |view, cx| view.update_blink(true, cx));
    assert!(view.read_with(cx, |view, _| view.is_blinking()));
    let toggles_before = view.read_with(cx, |view, _| view.stats().blink_toggles);
    cx.executor().advance_clock(Duration::from_millis(1200));
    cx.run_until_parked();
    let toggles_after = view.read_with(cx, |view, _| view.stats().blink_toggles);
    assert!(
        toggles_after > toggles_before,
        "the timer toggles the cursor while running"
    );

    view.update(cx, |view, cx| view.set_visible(false, cx));
    assert!(!view.read_with(cx, |view, _| view.is_blinking()));
    let toggles_hidden = view.read_with(cx, |view, _| view.stats().blink_toggles);
    cx.executor().advance_clock(Duration::from_secs(5));
    cx.run_until_parked();
    assert_eq!(
        view.read_with(cx, |view, _| view.stats().blink_toggles),
        toggles_hidden,
        "a hidden view stops the blink timer"
    );
}

#[gpui_kit::test]
fn output_after_resize_prepares_rows_and_hits_the_cache(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    let before = view.read_with(cx, |view, _| view.stats());

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render the first frame");
    let first = view.read_with(cx, |view, _| view.stats());
    assert_eq!(
        first.frames.saturating_sub(before.frames),
        1,
        "one render prepares one frame"
    );
    assert_eq!(
        first.snapshots.saturating_sub(before.snapshots),
        1,
        "one frame copies one visible-region snapshot"
    );
    assert!(
        first.cache_misses > 0,
        "building the first frame shapes rows"
    );

    // A second identical frame hits rows that were already shaped.
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("render the second frame");
    let second = view.read_with(cx, |view, _| view.stats());
    assert!(second.cache_hits > first.cache_hits);
    assert!(second.cache_hit_rate() > first.cache_hit_rate());
}

#[gpui_kit::test]
fn a_palette_change_recolors_rows_that_received_no_output(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    view.read_with(cx, |view, _| view.terminal.write(b"hello\r\nworld\r\n"));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the text");

    // No output follows, so Alacritty reports every text row as undamaged;
    // the new foreground must still reach them.
    let foreground = tterm_terminal::palette::Rgba::rgb(255, 0, 0);
    view.update(cx, |view, cx| {
        let mut palette = view.palette().clone();
        palette.foreground = foreground;
        view.set_palette(palette, cx);
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render with the new palette");

    view.read_with(cx, |view, _| {
        let frame = view.last_frame.as_ref().expect("a frame was rendered");
        for row in &frame.rows[..2] {
            assert!(!row.glyphs.is_empty());
            assert!(row.glyphs.iter().all(|glyph| glyph.color == foreground));
        }
    });
}

#[gpui_kit::test]
fn a_full_scrollback_generation_rebuilds_every_visible_row(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    view.update(cx, |view, _| {
        view.terminal.set_scrollback(3);
        for index in 0..40 {
            view.terminal.write(format!("seed-{index}\r\n").as_bytes());
        }
        view.terminal.scroll(Scroll::Delta(2));
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the scrolled history");
    let before = view.read_with(cx, |view, _| {
        view.last_frame.as_ref().expect("history frame").clone()
    });

    view.update(cx, |view, _| {
        let long = "x".repeat(220);
        view.terminal
            .write(format!("{long}\r\nnext\r\n").as_bytes());
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render after wrapped eviction");
    view.read_with(cx, |view, _| {
        let after = view.last_frame.as_ref().expect("updated frame");
        assert!(
            after.scrollback_generation() > before.scrollback_generation(),
            "history eviction advances the frame generation"
        );
        assert_eq!(after.rows.len(), after.snapshot.line_count());
        assert!(
            after.rows.iter().all(|row| !row.glyphs.is_empty()),
            "a generation change never publishes a blank or partial frame"
        );
    });
}

#[gpui_kit::test]
fn activating_a_view_focuses_it_and_reports_its_grid_again(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let resizes = Rc::new(RefCell::new(Vec::new()));
    let resize_sink = Rc::clone(&resizes);
    let (handle, view) = cx.update(|cx| {
        let bounds = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(800.0), px(600.0)),
        };
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            },
            cx,
            |_, cx| {
                let sink = Rc::clone(&resize_sink);
                cx.new(|cx| {
                    TerminalView::new(
                        cx,
                        terminal(),
                        TerminalViewConfig {
                            resize: Some(Rc::new(move |grid, cell| {
                                sink.borrow_mut().push((grid, cell));
                            })),
                            ..TerminalViewConfig::default()
                        },
                    )
                })
            },
        )
        .expect("open the terminal test window")
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the first frame");
    let before = resizes.borrow().len();
    assert!(before >= 1, "the first frame measured the grid");

    view.update(cx, |view, cx| view.deactivate(cx));
    assert!(!view.read_with(cx, |view, _| view.is_visible()));

    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| view.activate(window, cx));
        let focus = view.read(cx).focus_handle();
        assert_eq!(window.focused(cx), Some(focus));
    })
    .expect("activate the view");
    assert!(view.read_with(cx, |view, _| view.is_visible()));
    assert!(
        resizes.borrow().len() > before,
        "activation reports the current grid to the session again"
    );

    let (laid_out_before, damage_reuses_before) = view.read_with(cx, |view, _| {
        let stats = view.stats();
        (stats.rows_laid_out, stats.damage_reuses)
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render after reactivation");
    view.read_with(cx, |view, _| {
        let stats = view.stats();
        assert_eq!(
            stats.rows_laid_out, laid_out_before,
            "reactivating at the same grid must reuse cached rows without reshaping"
        );
        assert!(
            stats.damage_reuses > damage_reuses_before,
            "undamaged rows must reuse the previous frame after reactivation"
        );
    });
}

#[gpui_kit::test]
fn padding_fits_the_grid_and_a_live_change_refits_the_model(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the first frame");

    view.update(cx, |view, cx| {
        view.set_padding(TerminalPadding::new(11, 7, 5), cx)
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render with the padding");

    view.read_with(cx, |view, _| {
        let content = view.content_bounds().expect("a content rectangle");
        let metrics = view.cell_geometry().expect("measured metrics");
        assert_eq!(content.origin.x, px(11.0));
        assert_eq!(
            view.input_origin.expect("the grid origin").x,
            content.origin.x
        );
        let expected = super::font::grid_for(
            content.size.width,
            content.size.height,
            &metrics,
            view.model().scrollback() > 0,
        );
        assert_eq!(view.grid_size().expect("the fitted grid"), expected);
        assert_eq!(
            view.model().grid_size(),
            view.grid_size().expect("the grid")
        );
    });
}

#[gpui_kit::test]
fn an_alternate_screen_frame_starts_at_the_content_top(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the first frame");

    // One pixel of bottom padding leaves a 599 px content height. That is
    // prime, so no measured cell height divides it and a partial row remains.
    view.update(cx, |view, cx| {
        view.set_padding(TerminalPadding::new(0, 0, 1), cx);
        view.terminal.write(b"\x1b[?1049h\x1b[999;1Hfull screen");
    });
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the alternate screen");

    view.read_with(cx, |view, _| {
        let content = view.content_bounds().expect("a content rectangle");
        let metrics = view.cell_geometry().expect("measured metrics");
        let grid = view.grid_size().expect("the fitted grid");
        let origin = view.input_origin.expect("the grid origin");
        assert!(view.model().snapshot().modes().contains(Modes::ALT_SCREEN));

        assert_eq!(origin.y, content.origin.y);
        let grid_bottom = origin.y + px(grid.screen_lines as f32 * metrics.cell_height);
        assert!(
            grid_bottom < content.bottom(),
            "the unused partial row belongs below the grid"
        );
    });
}

#[test]
fn the_config_defaults_match_the_frontend() {
    let config = TerminalViewConfig::default();
    assert_eq!(config.font.size, 14.0);
    assert_eq!(config.font.line_height, 1.0);
    assert_eq!(config.font.letter_spacing, 0.0);
    assert!(config.input.is_none());
}
