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

pub(super) fn open_test_window<V: gpui_kit::Render>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> Entity<V> + 'static,
) -> (gpui_kit::AnyWindowHandle, Entity<V>) {
    let opened = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&opened);
    cx.update(|cx| {
        let task = gpui_kit::open_window(options, cx, build);
        cx.spawn(async move |_| {
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    opened
        .borrow_mut()
        .take()
        .expect("open_window task resolved")
        .expect("open the terminal test window")
}

fn open_window(cx: &mut TestAppContext) -> (gpui_kit::AnyWindowHandle, Entity<TerminalView>) {
    cx.update(gpui_kit::init);
    let bounds = Bounds {
        origin: point(px(0.0), px(0.0)),
        size: size(px(800.0), px(600.0)),
    };
    open_test_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        },
        |_, cx| cx.new(|cx| TerminalView::new(cx, terminal(), TerminalViewConfig::default())),
    )
}

fn visible_rows(view: &TerminalView) -> Vec<String> {
    let frame = view.last_frame.as_ref().expect("a prepared frame");
    frame
        .snapshot
        .rows()
        .iter()
        .map(|row| {
            row.cells()
                .iter()
                .map(|cell| cell.ch)
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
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
fn visible_output_coalesces_and_survives_blink_only_frames(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        let before = view.read(cx).stats().redraw_requests;

        for index in 0..10 {
            view.update(cx, |view, cx| {
                view.model().write(format!("line-{index}\r\n").as_bytes());
                view.notify_output(cx);
            });
        }
        assert_eq!(
            view.read(cx).stats().redraw_requests,
            before + 1,
            "independent output updates share one redraw request"
        );

        window.render_frame(cx);
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.stats().redraw_requests,
                before + 1,
                "preparing the frame does not issue another request"
            );
            let rows = visible_rows(view);
            assert!(
                rows.iter().any(|row| row == "line-9"),
                "the frame shows the latest output: {rows:?}"
            );
        });

        view.update(cx, |view, cx| {
            view.model().write(b"after-frame\r\n");
            view.notify_output(cx);
        });
        assert_eq!(
            view.read(cx).stats().redraw_requests,
            before + 2,
            "output after a prepared frame asks for another frame"
        );
        window.render_frame(cx);
        view.read_with(cx, |view, _| {
            let rows = visible_rows(view);
            assert!(
                rows.iter().any(|row| row == "after-frame"),
                "the next frame shows the new output: {rows:?}"
            );
        });

        view.update(cx, |view, cx| view.notify_output(cx));
        view.update(cx, |view, cx| view.refresh_view(cx));
        assert_eq!(
            view.read(cx).stats().redraw_requests,
            before + 4,
            "an explicit refresh still requests a frame while output is pending"
        );
        window.render_frame(cx);

        view.update(cx, |view, cx| {
            view.model().write(b"blink-output\r\n");
            view.notify_output(cx);
        });
        view.update(cx, |view, _| view.blink_only = true);
        window.render_frame(cx);
        view.read_with(cx, |view, _| {
            let rows = visible_rows(view);
            assert!(
                rows.iter().any(|row| row == "blink-output"),
                "a blink-only frame must not hide pending output: {rows:?}"
            );
        });
    })
    .expect("update the terminal window");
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
    let bounds = Bounds {
        origin: point(px(0.0), px(0.0)),
        size: size(px(800.0), px(600.0)),
    };
    let (handle, view) = open_test_window(
        cx,
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..WindowOptions::default()
        },
        move |_, cx| {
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
    );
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

fn render(handle: gpui_kit::AnyWindowHandle, cx: &mut TestAppContext) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render the terminal window");
}

fn assert_grid_origin(
    handle: gpui_kit::AnyWindowHandle,
    view: &Entity<TerminalView>,
    cx: &mut TestAppContext,
    expected: gpui_kit::Point<gpui_kit::Pixels>,
    context: &str,
) {
    render(handle, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(
            view.input_origin.expect("the grid origin"),
            expected,
            "the grid origin moved after {context}"
        );
    });
}

#[gpui_kit::test]
fn the_grid_origin_stays_fixed_while_the_screen_changes(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    render(handle, cx);

    // One pixel of bottom padding makes the content 599 px tall, a prime that
    // leaves a partial row below the grid for the measured cell height.
    view.update(cx, |view, cx| {
        view.set_padding(TerminalPadding::new(0, 0, 1), cx);
    });
    render(handle, cx);
    let (origin, content, grid, metrics) = view.read_with(cx, |view, _| {
        (
            view.input_origin.expect("the grid origin"),
            view.content_bounds().expect("the content rectangle"),
            view.grid_size().expect("the fitted grid"),
            view.cell_geometry().expect("measured metrics"),
        )
    });
    assert_eq!(
        origin,
        super::layout::grid_origin(content, metrics.scale_factor)
    );
    assert!(
        origin.y + px(grid.screen_lines as f32 * metrics.cell_height) < content.bottom(),
        "the fixture must leave a partial row below the grid"
    );

    // First fill across frames, alternating text and CRLF.
    let rows = grid.screen_lines;
    for index in 0..rows {
        view.update(cx, |view, cx| {
            view.model().write(format!("line {index}").as_bytes());
            view.notify_output(cx);
        });
        assert_grid_origin(handle, &view, cx, origin, "text output");
        if index + 1 < rows {
            view.update(cx, |view, cx| {
                view.model().write(b"\r\n");
                view.notify_output(cx);
            });
            assert_grid_origin(handle, &view, cx, origin, "CRLF");
        }
    }

    view.update(cx, |view, cx| {
        view.model().write(b"\x1b[2J\x1b[H");
        view.notify_output(cx);
    });
    assert_grid_origin(handle, &view, cx, origin, "clearing the screen");

    // Repeated output through scrolling into history.
    for index in 0..rows + 2 {
        view.update(cx, |view, cx| {
            view.model().write(format!("out {index}").as_bytes());
            view.notify_output(cx);
        });
        assert_grid_origin(handle, &view, cx, origin, "scrolling output");
        view.update(cx, |view, cx| {
            view.model().write(b"\r\n");
            view.notify_output(cx);
        });
        assert_grid_origin(handle, &view, cx, origin, "scrolling CRLF");
    }
    view.read_with(cx, |view, _| {
        assert!(view.model().snapshot().history_size() > 0);
    });

    view.update(cx, |view, cx| {
        view.model().scroll(Scroll::Delta(3));
        view.refresh_view(cx);
    });
    assert_grid_origin(handle, &view, cx, origin, "scrolling back");
    view.read_with(cx, |view, _| {
        assert!(view.model().snapshot().is_scrolled_back());
    });

    view.update(cx, |view, cx| {
        view.model().write(b"\x1b[?1049h\x1b[2J\x1b[Halternate");
        view.notify_output(cx);
    });
    assert_grid_origin(handle, &view, cx, origin, "entering the alternate screen");
    view.read_with(cx, |view, _| {
        assert!(view.model().snapshot().modes().contains(Modes::ALT_SCREEN));
    });
    view.update(cx, |view, cx| {
        view.model().write(b"\x1b[?1049l");
        view.notify_output(cx);
    });
    assert_grid_origin(handle, &view, cx, origin, "leaving the alternate screen");
    view.read_with(cx, |view, _| {
        assert!(!view.model().snapshot().modes().contains(Modes::ALT_SCREEN));
    });
}

fn fill_numbered_rows(
    handle: gpui_kit::AnyWindowHandle,
    view: &Entity<TerminalView>,
    cx: &mut TestAppContext,
) {
    render(handle, cx);
    let rows = view.read_with(cx, |view, _| {
        view.grid_size().expect("the fitted grid").screen_lines
    });
    view.update(cx, |view, cx| {
        for index in 0..rows {
            if index > 0 {
                view.model().write(b"\r\n");
            }
            view.model().write(format!("row-{index}").as_bytes());
        }
        view.notify_output(cx);
    });
    render(handle, cx);
    view.read_with(cx, |view, _| {
        let rows = visible_rows(view);
        let last = rows.len() - 1;
        assert_eq!(rows[0], "row-0");
        assert_eq!(rows[last], format!("row-{last}"));
    });
}

#[gpui_kit::test]
fn one_line_output_smooths_and_chunked_last_line_keeps_it_running(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    fill_numbered_rows(handle, &view, cx);
    let (cell_height, scale) = view.read_with(cx, |view, _| {
        let metrics = view.cell_geometry().expect("measured cell");
        (metrics.cell_height, metrics.scale_factor)
    });
    let one_line = px((cell_height * scale).round() / scale);

    view.update(cx, |view, cx| {
        view.model().write(b"\r\n");
        view.notify_output(cx);
    });
    render(handle, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.smooth.offset(), one_line);
        assert!(view.smooth.is_animating());
    });

    let after_scroll = view.read_with(cx, |view, _| view.stats().snapshots);
    cx.executor().advance_clock(Duration::from_millis(25));
    render(handle, cx);
    let middle = view.read_with(cx, |view, _| {
        assert_eq!(
            view.stats().snapshots,
            after_scroll,
            "a continuation frame reuses the snapshot"
        );
        let offset = view.smooth.offset();
        assert!(offset > px(0.0) && offset < one_line);
        offset
    });
    assert!(view.read_with(cx, |view, _| view.smooth.is_animating()));

    view.update(cx, |view, cx| {
        view.model().write(b"chunk-");
        view.notify_output(cx);
    });
    render(handle, cx);
    cx.executor().advance_clock(Duration::from_millis(10));
    view.update(cx, |view, cx| {
        view.model().write(b"done");
        view.notify_output(cx);
    });
    render(handle, cx);
    let final_snapshots = view.read_with(cx, |view, _| {
        let offset = view.smooth.offset();
        assert!(
            offset > px(0.0) && offset < middle,
            "chunked last-line output keeps the transition running"
        );
        view.stats().snapshots
    });

    cx.executor().advance_clock(Duration::from_millis(15));
    render(handle, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.smooth.offset(), px(0.0));
        assert_eq!(view.stats().snapshots, final_snapshots);
        let rows = visible_rows(view);
        assert_eq!(rows[0], "row-1");
        assert_eq!(rows[rows.len() - 1], "chunk-done");
    });
}

#[gpui_kit::test]
fn reduced_motion_and_scrolled_back_output_skip_smoothing(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    fill_numbered_rows(handle, &view, cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    view.update(cx, |view, cx| {
        view.model().write(b"\r\nmotion");
        view.notify_output(cx);
    });
    render(handle, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.smooth.offset(), px(0.0));
        let rows = visible_rows(view);
        assert_eq!(rows[0], "row-1");
        assert_eq!(rows[rows.len() - 1], "motion");
    });

    cx.update(|cx| cx.set_reduce_motion(false));
    view.update(cx, |view, cx| {
        view.model().scroll(Scroll::Delta(1));
        view.model().write(b"\r\nhistory");
        view.notify_output(cx);
    });
    render(handle, cx);
    view.read_with(cx, |view, _| {
        let frame = view.last_frame.as_ref().expect("a prepared frame");
        assert!(frame.snapshot.is_scrolled_back());
        assert_eq!(view.smooth.offset(), px(0.0));
    });
}

#[gpui_kit::test]
fn output_jumps_more_than_six_lines_without_animating(cx: &mut TestAppContext) {
    let (handle, view) = open_window(cx);
    fill_numbered_rows(handle, &view, cx);
    view.update(cx, |view, cx| {
        view.model().write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\njump");
        view.notify_output(cx);
    });
    render(handle, cx);
    view.read_with(cx, |view, _| {
        assert_eq!(view.smooth.offset(), px(0.0));
        assert!(!view.smooth.is_animating());
        let rows = visible_rows(view);
        assert_eq!(rows[0], "row-7");
        assert_eq!(rows[rows.len() - 1], "jump");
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
