//! Independent self checks for the drawing path.
//!
//! The five tests below are end-to-end regressions: a blink redraw reuses
//! every cached row, one dirty row costs one miss, an idle or hidden view
//! wakes nothing, a resize reports only real grid changes, and mouse reports
//! follow the program's protocol. They read the view's counters after real
//! headless frames, so a change in layout or invalidation fails a measurement
//! instead of only changing a number.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext, Bounds, Context, Entity, Pixels, TestAppContext, Window,
    WindowBounds, WindowOptions, point, px, size,
};
use tterm_terminal::grid::{CellSize, GridPoint, GridSize};
use tterm_terminal::mode::Modes;
use tterm_terminal::terminal::{Config, Terminal};

use crate::input::mouse::{ButtonState, MouseButton, MouseModifiers, encode_button};

use super::blink::{BLINK_INTERVAL, BlinkState};
use super::composition::TRANSIENT_HIDE;
use super::font::grid_for;
use super::{TerminalView, TerminalViewConfig, ViewStats};

/// The window size a frame test starts from.
const WINDOW_WIDTH: f32 = 800.0;
const WINDOW_HEIGHT: f32 = 600.0;

/// The length of an idle wait; long enough for several blink intervals.
const IDLE_WAIT: Duration = Duration::from_secs(5);

fn bounds(width: f32, height: f32) -> Bounds<Pixels> {
    Bounds {
        origin: point(px(0.0), px(0.0)),
        size: size(px(width), px(height)),
    }
}

fn model() -> Arc<Terminal> {
    Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ))
}

/// A headless view, its model and the grid changes the session heard.
struct Harness {
    window: AnyWindowHandle,
    view: Entity<TerminalView>,
    model: Arc<Terminal>,
    resizes: Rc<RefCell<Vec<(GridSize, CellSize)>>>,
}

impl Harness {
    fn new(cx: &mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let model = model();
        let resizes = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&resizes);
        let (window, view) = cx.update(|cx| {
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds(
                        WINDOW_WIDTH,
                        WINDOW_HEIGHT,
                    ))),
                    ..WindowOptions::default()
                },
                cx,
                |_, cx| {
                    let model = Arc::clone(&model);
                    cx.new(|cx| {
                        TerminalView::new(
                            cx,
                            model,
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
            .expect("open the terminal self-check window")
        });
        Self {
            window,
            view,
            model,
            resizes,
        }
    }

    /// Makes the window active and gives the view keyboard focus.
    ///
    /// Activation is applied by the platform's foreground executor, which is
    /// why it needs the parked run before the next frame.
    fn activate(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.activate_window();
            let focus = self.view.read(cx).focus_handle();
            window.focus(&focus, cx);
        })
        .expect("activate the terminal self-check window");
        cx.run_until_parked();
    }

    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut TerminalView, &mut Window, &mut Context<TerminalView>) -> R,
    ) -> R {
        cx.update_window(self.window, |_, window, cx| {
            self.view.update(cx, |view, cx| f(view, window, cx))
        })
        .expect("update the terminal self-check view")
    }

    /// Renders one frame through the element, as a window does.
    fn draw(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
        })
        .expect("draw the terminal self-check view");
    }

    /// Prepares a frame for an explicit element rectangle.
    fn prepare(&self, cx: &mut TestAppContext, bounds: Bounds<Pixels>) {
        self.update(cx, |view, window, cx| {
            view.prepare(bounds, window, cx);
        });
    }

    /// Writes model output and lets the view ask for its frame.
    ///
    /// The notification flushes into exactly one prepared frame before the
    /// update returns, which is the frame real output draws.
    fn output(&self, cx: &mut TestAppContext, bytes: &[u8]) {
        self.model.write(bytes);
        self.update(cx, |view, _, cx| view.notify_output(cx));
    }

    /// Waits out the single IME re-anchor wake-up a hidden cursor arms.
    ///
    /// Hiding the cursor is not a repeating wake-up, but it does ask for one
    /// frame after the transient hide so a composition can re-anchor. The
    /// idle measurement below has to happen after that one frame.
    fn settle_transient_hide(&self, cx: &mut TestAppContext) {
        cx.executor()
            .advance_clock(TRANSIENT_HIDE + Duration::from_millis(10));
        cx.run_until_parked();
        self.draw(cx);
    }

    fn stats(&self, cx: &mut TestAppContext) -> ViewStats {
        self.view.read_with(cx, |view, _| view.stats())
    }

    /// The row cache's miss and damage-reuse counters.
    fn cached(&self, cx: &mut TestAppContext) -> (u64, u64) {
        self.view.read_with(cx, |view, _| {
            let stats = view.cache.stats();
            (stats.misses, stats.damage_reuses)
        })
    }

    fn grid(&self, cx: &mut TestAppContext) -> GridSize {
        self.view
            .read_with(cx, |view, _| view.grid_size())
            .expect("a prepared grid")
    }

    /// The content rectangle of the last prepared frame.
    fn content_bounds(&self, cx: &mut TestAppContext) -> Bounds<Pixels> {
        self.view
            .read_with(cx, |view, _| view.content_bounds())
            .expect("a content rectangle")
    }

    fn resized(&self) -> usize {
        self.resizes.borrow().len()
    }

    fn last_resize(&self) -> (GridSize, CellSize) {
        *self.resizes.borrow().last().expect("a resize report")
    }

    /// Asserts that the view stopped blinking and that a long wait neither
    /// toggles the cursor nor produces a frame.
    fn assert_idle(&self, cx: &mut TestAppContext, what: &str) {
        assert!(
            !self.view.read_with(cx, |view, _| view.is_blinking()),
            "{what} must stop the blink timer"
        );
        let before = self.stats(cx);
        cx.executor().advance_clock(IDLE_WAIT);
        cx.run_until_parked();
        let after = self.stats(cx);
        assert_eq!(
            after.blink_toggles, before.blink_toggles,
            "{what} must not toggle the cursor while idle"
        );
        assert_eq!(
            after.frames, before.frames,
            "{what} must not schedule a frame while idle"
        );
    }
}

/// A cursor whose blink phase toggles reuses the whole previous frame: no
/// snapshot, no shaped row and no cache miss.
#[gpui_kit::test]
fn a_blink_redraw_reuses_every_cached_row(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.activate(cx);
    h.output(cx, b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n\x1b[1 q");
    assert!(
        h.view.read_with(cx, |view, _| view.is_blinking()),
        "a focused active view with a blinking cursor starts the timer"
    );

    let before = h.stats(cx);
    let (misses_before, _) = h.cached(cx);
    cx.executor()
        .advance_clock(BLINK_INTERVAL + Duration::from_millis(10));
    cx.run_until_parked();
    let after = h.stats(cx);
    let (misses_after, _) = h.cached(cx);
    assert_eq!(
        after.blink_toggles,
        before.blink_toggles + 1,
        "one blink interval toggles the phase once"
    );
    assert_eq!(
        after.frames,
        before.frames + 1,
        "the blink tick prepares exactly one frame"
    );
    assert_eq!(
        after.blink_reuses,
        before.blink_reuses + 1,
        "a blink frame reuses the previous snapshot and rows"
    );
    assert_eq!(
        misses_after, misses_before,
        "no cached row was shaped again"
    );
    assert_eq!(after.cache_misses, before.cache_misses);
    assert_eq!(after.rows_laid_out, before.rows_laid_out);
    assert_eq!(
        after.snapshots, before.snapshots,
        "a blink frame takes no new snapshot"
    );
}

/// One changed row costs one miss; every untouched row reuses the previous
/// frame's layout instead of being shaped again.
#[gpui_kit::test]
fn one_dirty_row_costs_one_miss(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.activate(cx);
    // The trailing home leaves the cursor on row 0, so the update below only
    // damages that row: Alacritty reports the old and the new cursor row.
    h.output(
        cx,
        b"row-0\r\nrow-1\r\nrow-2\r\nrow-3\r\nrow-4\r\n\x1b[1;1H",
    );
    let screen_lines = h.grid(cx).screen_lines;
    assert!(
        screen_lines > 5,
        "the fixture needs blank rows below its text, not {screen_lines}"
    );

    let before = h.stats(cx);
    let (misses_before, damage_before) = h.cached(cx);
    h.model.write(b"\x1b[1;1Hupdated-row-0-unique");
    h.update(cx, |view, _, cx| view.notify_output(cx));

    let after = h.stats(cx);
    let (misses_after, damage_after) = h.cached(cx);
    assert_eq!(
        after.frames,
        before.frames + 1,
        "the output prepared exactly one frame"
    );
    assert_eq!(
        misses_after,
        misses_before + 1,
        "only the damaged row is shaped again"
    );
    assert_eq!(after.cache_misses, before.cache_misses + 1);
    assert_eq!(after.rows_laid_out, before.rows_laid_out + 1);
    let reused = (screen_lines - 1) as u64;
    assert!(
        damage_after >= damage_before + reused,
        "the untouched rows reuse their layouts: {} reuses < {reused}",
        damage_after - damage_before
    );
    assert!(after.damage_reuses >= before.damage_reuses + reused);

    let text: String = h.model.snapshot().rows()[0]
        .cells()
        .iter()
        .map(|cell| cell.ch)
        .collect::<String>()
        .trim_end()
        .to_string();
    assert_eq!(text, "updated-row-0-unique", "the update reached the frame");
}

/// Hiding the view stops the timer at once, and a hidden view wakes nothing.
#[gpui_kit::test]
fn hiding_the_view_stops_blinking_and_wakes_nothing(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.activate(cx);
    h.output(cx, b"prompt\r\n\x1b[1 q");
    assert!(h.view.read_with(cx, |view, _| view.is_blinking()));

    h.update(cx, |view, _, cx| view.set_visible(false, cx));
    assert!(
        !h.view.read_with(cx, |view, _| view.is_blinking()),
        "hiding stops the timer immediately"
    );
    let before = h.stats(cx);
    cx.executor().advance_clock(IDLE_WAIT);
    cx.run_until_parked();
    let after = h.stats(cx);
    assert_eq!(
        after.blink_toggles, before.blink_toggles,
        "a hidden view never toggles the cursor"
    );
    assert_eq!(
        after.frames, before.frames,
        "a hidden view schedules no frame"
    );
}

/// Every condition is required before the blink timer may run.
#[test]
fn blinking_requires_every_active_condition() {
    assert!(BlinkState::should_run(true, true, true, true, true));
    assert!(
        !BlinkState::should_run(false, true, true, true, true),
        "a hidden view must not blink"
    );
    assert!(
        !BlinkState::should_run(true, false, true, true, true),
        "an unfocused view must not blink"
    );
    assert!(
        !BlinkState::should_run(true, true, false, true, true),
        "an inactive window must not blink"
    );
    assert!(
        !BlinkState::should_run(true, true, true, false, true),
        "a view that draws no cursor must not blink"
    );
    assert!(
        !BlinkState::should_run(true, true, true, true, false),
        "a program that disabled blinking must not blink"
    );
}

/// Unfocused windows, hidden cursors and non-blinking cursors are idle: no
/// timer, no toggle and no frame.
#[gpui_kit::test]
fn idle_window_states_schedule_no_blink_frame(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.activate(cx);
    h.output(cx, b"prompt\r\n\x1b[1 q");
    assert!(h.view.read_with(cx, |view, _| view.is_blinking()));

    cx.update_window(h.window, |_, window, cx| window.blur(cx))
        .expect("blur the terminal self-check window");
    h.draw(cx);
    h.assert_idle(cx, "an unfocused window");

    h.activate(cx);
    h.output(cx, b"\x1b[?12l");
    h.assert_idle(cx, "a non-blinking cursor");

    h.activate(cx);
    h.output(cx, b"\x1b[?25l");
    h.settle_transient_hide(cx);
    h.assert_idle(cx, "a hidden cursor");
}

/// A resize reports the measured grid once; a bounds change that floors to
/// the same grid reports nothing, and the model's minimum clamps a tiny grid.
#[gpui_kit::test]
fn a_resize_reports_only_real_grid_changes(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.prepare(cx, bounds(WINDOW_WIDTH, WINDOW_HEIGHT));
    let metrics = h
        .view
        .read_with(cx, |view, _| view.cell_geometry())
        .expect("measured cell metrics");
    let content = h.content_bounds(cx);
    let has_scrollback = h.model.scrollback() > 0;
    let expected = grid_for(
        content.size.width,
        content.size.height,
        &metrics,
        has_scrollback,
    );
    assert_eq!(h.grid(cx), expected, "the frame fits the measured grid");
    assert_eq!(h.resized(), 1, "the first prepare reports the grid once");
    assert_eq!(h.last_resize(), (expected, metrics.model_cell_size()));
    assert_eq!(h.stats(cx).resizes, 1);

    // One pixel more floors to the same columns and rows, so it is not a
    // resize and must not reach the session a second time.
    let unchanged = h.stats(cx);
    h.prepare(cx, bounds(WINDOW_WIDTH + 1.0, WINDOW_HEIGHT + 1.0));
    assert_eq!(h.grid(cx), expected);
    assert_eq!(h.resized(), 1, "an unchanged grid is not reported again");
    assert_eq!(h.stats(cx).resizes, unchanged.resizes);

    // Four pixels leave no room at all: grid_for floors to zero and
    // GridSize::new raises the result to the model's minimum.
    h.prepare(cx, bounds(4.0, 4.0));
    let tiny = h.grid(cx);
    assert_eq!(tiny, GridSize::new(0, 0));
    assert_eq!(
        tiny,
        GridSize {
            columns: 2,
            screen_lines: 1
        }
    );
    assert_eq!(h.resized(), 2, "the tiny grid is reported");
    assert_eq!(h.last_resize().0, tiny);

    // A clearly different size measures a new grid and reaches the session.
    h.prepare(cx, bounds(640.0, 480.0));
    let smaller = h.grid(cx);
    let content = h.content_bounds(cx);
    let narrowed = grid_for(
        content.size.width,
        content.size.height,
        &metrics,
        has_scrollback,
    );
    assert_ne!(smaller, expected);
    assert_eq!(smaller, narrowed);
    assert_eq!(h.resized(), 3, "the smaller grid is reported");
    assert_eq!(h.last_resize().0, smaller);
}

/// Mode 1000 alone speaks the X10 encoding; mode 1006 switches every report
/// to the SGR encoding.
#[test]
fn mouse_reports_follow_the_program_mode() {
    let model = Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    );
    model.write(b"\x1b[?1000h");
    let modes = model.snapshot().modes();
    assert!(modes.contains(Modes::MOUSE_REPORT_CLICK));
    assert!(!modes.contains(Modes::SGR_MOUSE));

    // X10: ESC [ M then 32 + button, 32 + 1 + column, 32 + 1 + line.
    let point = GridPoint::new(2, 5);
    assert_eq!(
        encode_button(
            point,
            MouseButton::Left,
            ButtonState::Pressed,
            MouseModifiers::default(),
            modes
        )
        .as_deref(),
        Some(b"\x1b[M &#".as_slice())
    );
    assert_eq!(
        encode_button(
            point,
            MouseButton::Right,
            ButtonState::Released,
            MouseModifiers::default(),
            modes
        )
        .as_deref(),
        Some(b"\x1b[M#&#".as_slice()),
        "the X10 release code is 3 whatever the button was"
    );

    model.write(b"\x1b[?1006h");
    let modes = model.snapshot().modes();
    assert!(modes.contains(Modes::MOUSE_REPORT_CLICK));
    assert!(modes.contains(Modes::SGR_MOUSE));
    assert_eq!(
        encode_button(
            point,
            MouseButton::Left,
            ButtonState::Pressed,
            MouseModifiers::default(),
            modes
        )
        .as_deref(),
        Some(b"\x1b[<0;6;3M".as_slice())
    );
    assert_eq!(
        encode_button(
            point,
            MouseButton::Left,
            ButtonState::Released,
            MouseModifiers::default(),
            modes
        )
        .as_deref(),
        Some(b"\x1b[<0;6;3m".as_slice()),
        "SGR keeps the button code and marks the release in the final byte"
    );
}
