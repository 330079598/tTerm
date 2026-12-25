//! Unit and integration tests for smooth cursor movement and the cursor trail.

use std::time::{Duration, Instant};

use gpui_kit::TestAppContext;
use tterm_terminal::grid::GridSize;
use tterm_terminal::snapshot::CursorShape;

use super::TerminalViewConfig;
use super::font::CellGeometry;
use super::input_tests::Harness;
use super::paint::CursorPaint;
use super::smooth_cursor::trail::shape_rect;
use super::smooth_cursor::{
    CURSOR_DURATION, CursorAnimationConfig, CursorRect, EXPLICIT_INPUT_WINDOW, SmoothCursor,
    SmoothCursorMode, SmoothCursorRequest, TRAIL_SLOW_DURATION, TRANSIENT_HIDE_WINDOW,
};

fn metrics() -> CellGeometry {
    CellGeometry {
        cell_width: 8.0,
        cell_height: 16.0,
        font_size: 14.0,
        baseline: 12.0,
        scale_factor: 1.0,
    }
}

fn cursor(row: usize, column: usize, width_cells: usize, shape: CursorShape) -> CursorPaint {
    CursorPaint {
        row,
        column,
        width_cells,
        shape,
        focused: true,
    }
}

fn request(cursor: Option<CursorPaint>, now: Instant) -> SmoothCursorRequest {
    SmoothCursorRequest {
        cursor,
        is_prediction: false,
        grid: GridSize::new(80, 24),
        metrics: metrics(),
        style_epoch: 0,
        alt_screen: false,
        display_offset: 0,
        scrollback_generation: 0,
        bounds_changed: false,
        scroll_shift: None,
        focused: true,
        visible: true,
        reduce_motion: false,
        composition_active: false,
        preedit_active: false,
        now,
        scale_factor: 1.0,
    }
}

fn config(mode: SmoothCursorMode, trail: bool) -> CursorAnimationConfig {
    CursorAnimationConfig { mode, trail }
}

#[test]
fn mode_names_and_shape_geometry_match_the_contract() {
    assert_eq!(SmoothCursorMode::from_config("off"), SmoothCursorMode::Off);
    assert_eq!(
        SmoothCursorMode::from_config("explicit"),
        SmoothCursorMode::Explicit
    );
    assert_eq!(SmoothCursorMode::from_config("on"), SmoothCursorMode::On);
    assert_eq!(
        SmoothCursorMode::from_config("unknown"),
        SmoothCursorMode::Off
    );

    let block = CursorRect {
        x: 8.0,
        y: 16.0,
        width: 16.0,
        height: 16.0,
    };
    assert_eq!(shape_rect(block, CursorShape::Block), block);
    assert_eq!(shape_rect(block, CursorShape::HollowBlock), block);
    assert_eq!(
        shape_rect(block, CursorShape::Beam),
        CursorRect {
            width: 2.0,
            ..block
        }
    );
    assert_eq!(
        shape_rect(block, CursorShape::Underline),
        CursorRect {
            y: 30.0,
            height: 2.0,
            ..block
        }
    );
}

#[test]
fn off_mode_never_animates() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::Off, false));
    let start = Instant::now();
    assert!(
        state
            .update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start))
            .is_none()
    );
    let moved = state.update(request(
        Some(cursor(2, 3, 1, CursorShape::Block)),
        start + Duration::from_millis(10),
    ));
    assert!(moved.is_none());
    assert!(!state.is_animating());
}

#[test]
fn on_mode_interpolates_position_and_width_then_settles() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    assert!(
        state
            .update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start))
            .is_none()
    );
    let move_now = start + Duration::from_millis(10);
    let first = state
        .update(request(Some(cursor(2, 3, 2, CursorShape::Block)), move_now))
        .expect("the move starts an animation");
    assert_eq!(
        first.rect,
        CursorRect {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 16.0,
        }
    );

    let mid = state
        .update(request(
            Some(cursor(2, 3, 2, CursorShape::Block)),
            move_now + Duration::from_millis(40),
        ))
        .expect("the animation is still live halfway");
    // Halfway through cubic ease-out is 0.875 of the distance.
    assert_eq!(mid.rect.x, 21.0);
    assert_eq!(mid.rect.y, 28.0);
    assert_eq!(mid.rect.width, 15.0);

    let settled = state.update(request(
        Some(cursor(2, 3, 2, CursorShape::Block)),
        move_now + CURSOR_DURATION,
    ));
    assert!(
        settled.is_none(),
        "the animation hands back to the crisp path"
    );
    assert!(!state.is_animating());
}

#[test]
fn mid_flight_retargeting_continues_from_the_interpolated_position() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
    let move_now = start + Duration::from_millis(10);
    state
        .update(request(Some(cursor(0, 3, 1, CursorShape::Block)), move_now))
        .expect("the first move animates");
    let mid_now = move_now + Duration::from_millis(40);
    let mid = state
        .update(request(Some(cursor(0, 3, 1, CursorShape::Block)), mid_now))
        .expect("the animation is live at the midpoint");
    assert_eq!(mid.rect.x, 21.0);

    let retargeted = state
        .update(request(Some(cursor(0, 6, 1, CursorShape::Block)), mid_now))
        .expect("retargeting keeps animating");
    assert_eq!(
        retargeted.rect.x, 21.0,
        "a retarget starts at the current interpolated position"
    );
    let later = state
        .update(request(
            Some(cursor(0, 6, 1, CursorShape::Block)),
            mid_now + Duration::from_millis(40),
        ))
        .expect("the retargeted animation continues");
    assert!(later.rect.x > 21.0 && later.rect.x < 48.0);
}

#[test]
fn explicit_mode_follows_recent_input_and_prediction_but_snaps_otherwise() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::Explicit, false));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
    let unsolicited = state.update(request(
        Some(cursor(0, 2, 1, CursorShape::Block)),
        start + Duration::from_millis(10),
    ));
    assert!(unsolicited.is_none(), "no explicit input means snap");
    assert!(!state.is_animating());

    state.note_explicit_input(start + Duration::from_millis(20));
    let typed_now = start + Duration::from_millis(30);
    let typed = state.update(request(
        Some(cursor(0, 4, 1, CursorShape::Block)),
        typed_now,
    ));
    assert!(typed.is_some(), "recent typing animates");
    assert!(state.is_animating());
    assert!(
        state
            .update(request(
                Some(cursor(0, 4, 1, CursorShape::Block)),
                typed_now + CURSOR_DURATION,
            ))
            .is_none()
    );
    assert!(!state.is_animating());

    let expired =
        start + Duration::from_millis(20) + EXPLICIT_INPUT_WINDOW + Duration::from_millis(1);
    let snap = state.update(request(Some(cursor(0, 6, 1, CursorShape::Block)), expired));
    assert!(snap.is_none(), "the explicit window has expired");
    assert!(!state.is_animating());

    let predicted = state.update(SmoothCursorRequest {
        is_prediction: true,
        ..request(
            Some(cursor(0, 8, 1, CursorShape::Block)),
            expired + Duration::from_millis(10),
        )
    });
    assert!(predicted.is_some(), "prediction animates without typing");
}

#[test]
fn trail_builds_a_hull_with_decaying_opacity_for_all_directions() {
    for (row, column) in [(0, 3), (3, 0), (3, 3)] {
        let mut state = SmoothCursor::new(config(SmoothCursorMode::On, true));
        let start = Instant::now();
        state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
        let move_now = start + Duration::from_millis(10);
        let first = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now,
            ))
            .expect("the move starts an animation");
        assert!(first.trail.is_none(), "a fresh move has no separation yet");

        let early = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(25),
            ))
            .expect("the trail animation is live");
        let trail = early.trail.expect("the trail is painted");
        assert!(trail.polygon.len() >= 3);
        assert!(trail.opacity > 0.0 && trail.opacity <= 0.62);

        let late = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(60),
            ))
            .expect("the trail is still fading");
        let late_trail = late.trail.expect("the late trail is painted");
        assert!(
            late_trail.opacity < trail.opacity,
            "the trail fades as it catches up"
        );
        assert!(
            state
                .update(request(
                    Some(cursor(row, column, 1, CursorShape::Block)),
                    move_now + TRAIL_SLOW_DURATION,
                ))
                .is_none(),
            "the trail animation ends at TRAIL_SLOW_DURATION"
        );
        assert!(!state.is_animating());
    }
}

#[test]
fn snap_conditions_skip_animation() {
    fn assert_snaps(mutate: impl FnOnce(&mut SmoothCursorRequest)) {
        let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
        let start = Instant::now();
        state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
        let mut next = request(
            Some(cursor(1, 2, 1, CursorShape::Block)),
            start + Duration::from_millis(10),
        );
        mutate(&mut next);
        assert!(state.update(next).is_none());
        assert!(!state.is_animating());
    }

    assert_snaps(|request| request.reduce_motion = true);
    assert_snaps(|request| request.focused = false);
    assert_snaps(|request| request.visible = false);
    assert_snaps(|request| request.bounds_changed = true);
    assert_snaps(|request| request.grid = GridSize::new(81, 24));
    assert_snaps(|request| {
        request.metrics = CellGeometry {
            cell_height: 18.0,
            ..metrics()
        };
    });
    assert_snaps(|request| request.style_epoch = 1);
    assert_snaps(|request| request.alt_screen = true);
    assert_snaps(|request| request.display_offset = 1);
    assert_snaps(|request| request.scrollback_generation = 1);
    assert_snaps(|request| request.composition_active = true);
    assert_snaps(|request| request.preedit_active = true);
}

#[test]
fn alt_screen_entry_and_exit_snap_while_moves_inside_animate() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));

    let mut enter = request(
        Some(cursor(0, 1, 1, CursorShape::Block)),
        start + Duration::from_millis(10),
    );
    enter.alt_screen = true;
    assert!(
        state.update(enter).is_none(),
        "entering the alt screen snaps"
    );
    assert!(!state.is_animating());

    let mut inside = request(
        Some(cursor(0, 2, 1, CursorShape::Block)),
        start + Duration::from_millis(20),
    );
    inside.alt_screen = true;
    let moved = state.update(inside);
    assert!(moved.is_some(), "moves within the alt screen still animate");
    assert!(state.is_animating());

    let mut exit = request(
        Some(cursor(0, 3, 1, CursorShape::Block)),
        start + Duration::from_millis(30),
    );
    exit.alt_screen = false;
    assert!(state.update(exit).is_none(), "leaving the alt screen snaps");
    assert!(!state.is_animating());
}

#[test]
fn hidden_cursor_and_hidden_shape_snap_on_next_appearance() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    assert!(state.update(request(None, start)).is_none());
    assert!(
        state
            .update(request(
                Some(cursor(0, 1, 1, CursorShape::Block)),
                start + Duration::from_millis(10),
            ))
            .is_none()
    );
    assert!(!state.is_animating());
    assert!(
        state
            .update(request(
                Some(cursor(0, 2, 1, CursorShape::Block)),
                start + Duration::from_millis(20),
            ))
            .is_some()
    );

    let mut shaped = SmoothCursor::new(config(SmoothCursorMode::On, false));
    shaped.update(request(Some(cursor(0, 0, 1, CursorShape::Hidden)), start));
    assert!(
        shaped
            .update(request(
                Some(cursor(0, 2, 1, CursorShape::Block)),
                start + Duration::from_millis(10),
            ))
            .is_none()
    );
    assert!(!shaped.is_animating());
}

#[test]
fn scroll_shift_moves_the_previous_anchor_with_the_content() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    state.update(request(Some(cursor(3, 0, 1, CursorShape::Block)), start));
    let mut shifted = request(
        Some(cursor(2, 0, 1, CursorShape::Block)),
        start + Duration::from_millis(10),
    );
    shifted.scroll_shift = Some(1);
    assert!(
        state.update(shifted).is_none(),
        "the anchor shifts with the content instead of animating"
    );
    assert!(!state.is_animating());
}

#[gpui_kit::test]
fn off_mode_is_the_default_and_adds_no_animation(cx: &mut TestAppContext) {
    let harness = Harness::new(cx);
    harness.view.read_with(cx, |view, _| {
        assert_eq!(view.cursor_animation(), CursorAnimationConfig::default());
        assert_eq!(view.cursor_animation().mode, SmoothCursorMode::Off);
    });
    harness.output(cx, b"abc");
    let after_output = harness.view.read_with(cx, |view, _| {
        assert!(!view.smooth_cursor.is_animating());
        view.stats()
    });
    cx.background_executor
        .advance_clock(Duration::from_millis(40));
    cx.run_until_parked();
    harness.view.read_with(cx, |view, _| {
        let after_wait = view.stats();
        assert_eq!(after_wait.frames, after_output.frames);
        assert_eq!(after_wait.snapshots, after_output.snapshots);
        assert_eq!(after_wait.blink_reuses, after_output.blink_reuses);
    });
}

#[test]
fn explicit_mode_lets_an_approved_glide_finish_past_the_input_window() {
    let start = Instant::now();
    let mut state = SmoothCursor::new(config(SmoothCursorMode::Explicit, false));
    assert!(
        state
            .update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start))
            .is_none()
    );
    state.note_explicit_input(start);
    let move_at = start + EXPLICIT_INPUT_WINDOW - Duration::from_millis(20);
    assert!(
        state
            .update(request(Some(cursor(0, 4, 1, CursorShape::Block)), move_at))
            .is_some()
    );
    let continuation_at = start + EXPLICIT_INPUT_WINDOW + Duration::from_millis(20);
    let mid = state
        .update(request(
            Some(cursor(0, 4, 1, CursorShape::Block)),
            continuation_at,
        ))
        .expect("an already-started glide should finish even past the grace window");
    assert!(mid.rect.x > 0.0 && mid.rect.x < 32.0);
}

#[gpui_kit::test]
fn on_mode_animates_reuses_snapshots_and_settles(cx: &mut TestAppContext) {
    let harness = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            cursor_animation: config(SmoothCursorMode::On, false),
            ..TerminalViewConfig::default()
        },
    );
    harness
        .view
        .read_with(cx, |view, _| assert!(!view.smooth_cursor.is_animating()));
    harness.output(cx, b"hello");
    let after_output = harness.view.read_with(cx, |view, _| {
        assert!(
            view.smooth_cursor.is_animating(),
            "moving the cursor starts a glide"
        );
        view.stats()
    });

    cx.executor().advance_clock(Duration::from_millis(40));
    harness.draw(cx);
    let after_mid = harness.view.read_with(cx, |view, _| {
        assert!(view.smooth_cursor.is_animating());
        assert_eq!(
            view.stats().snapshots,
            after_output.snapshots,
            "a continuation frame reuses the snapshot"
        );
        assert_eq!(
            view.stats().blink_reuses,
            after_output.blink_reuses,
            "cursor continuation is not counted as a blink reuse"
        );
        view.stats()
    });

    cx.executor().advance_clock(Duration::from_millis(100));
    harness.draw(cx);
    let after_settle = harness.view.read_with(cx, |view, _| {
        assert!(!view.smooth_cursor.is_animating());
        assert_eq!(
            view.stats().snapshots,
            after_mid.snapshots,
            "the settling frame reuses the snapshot"
        );
        view.stats()
    });

    harness.draw(cx);
    harness.view.read_with(cx, |view, _| {
        assert_eq!(
            view.stats().redraw_requests,
            after_settle.redraw_requests,
            "an idle settled view requests no extra redraws"
        );
    });
}

#[gpui_kit::test]
fn explicit_mode_animates_typing_and_snaps_unsolicited_output(cx: &mut TestAppContext) {
    let harness = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            cursor_animation: config(SmoothCursorMode::Explicit, false),
            ..TerminalViewConfig::default()
        },
    );
    cx.simulate_keystrokes(harness.window, "x");
    assert_eq!(&*harness.bytes.borrow(), b"x");
    harness.output(cx, b"x");
    harness.view.read_with(cx, |view, _| {
        assert!(
            view.smooth_cursor.is_animating(),
            "recent typing animates in explicit mode"
        );
    });

    cx.executor().advance_clock(CURSOR_DURATION);
    harness.draw(cx);
    harness
        .view
        .read_with(cx, |view, _| assert!(!view.smooth_cursor.is_animating()));

    cx.executor()
        .advance_clock(EXPLICIT_INPUT_WINDOW + Duration::from_millis(50));
    harness.output(cx, b"unsolicited");
    harness.view.read_with(cx, |view, _| {
        assert!(
            !view.smooth_cursor.is_animating(),
            "unsolicited output snaps after the explicit window"
        );
    });
}

#[gpui_kit::test]
fn reduce_motion_disables_smooth_cursor(cx: &mut TestAppContext) {
    let harness = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            cursor_animation: config(SmoothCursorMode::On, false),
            ..TerminalViewConfig::default()
        },
    );
    cx.update(|cx| cx.set_reduce_motion(true));
    harness.output(cx, b"hello");
    harness.view.read_with(cx, |view, _| {
        assert!(!view.smooth_cursor.is_animating());
    });
}

#[gpui_kit::test]
fn set_cursor_animation_updates_mode_and_trail_at_runtime(cx: &mut TestAppContext) {
    let harness = Harness::new(cx);
    let off = CursorAnimationConfig::default();
    let on_trail = config(SmoothCursorMode::On, true);
    harness.update(cx, |view, _, cx| {
        view.set_cursor_animation(on_trail, cx);
    });
    harness.view.read_with(cx, |view, _| {
        assert_eq!(view.cursor_animation(), on_trail);
    });

    harness.output(cx, b"abc");
    let redraws_before = harness.view.read_with(cx, |view, _| {
        assert!(view.smooth_cursor.is_animating());
        view.stats().redraw_requests
    });
    harness.update(cx, |view, _, cx| {
        view.set_cursor_animation(on_trail, cx);
    });
    harness.view.read_with(cx, |view, _| {
        assert_eq!(
            view.stats().redraw_requests,
            redraws_before,
            "an unchanged setter requests no redraw"
        );
    });
    harness.update(cx, |view, _, cx| {
        view.set_cursor_animation(off, cx);
    });
    harness.view.read_with(cx, |view, _| {
        assert_eq!(view.cursor_animation(), off);
        assert!(!view.smooth_cursor.is_animating());
        assert_eq!(
            view.stats().redraw_requests,
            redraws_before + 1,
            "cancelling an active animation asks for one redraw"
        );
    });
    harness.update(cx, |view, _, cx| {
        view.set_cursor_animation(off, cx);
    });
    harness.view.read_with(cx, |view, _| {
        assert_eq!(
            view.stats().redraw_requests,
            redraws_before + 1,
            "turning an already-off mode off does not redraw"
        );
    });
}

fn trail_extent_fractions(
    polygon: &[(f32, f32)],
    from_center: (f32, f32),
    target_center: (f32, f32),
    target_corners: [(f32, f32); 4],
) -> (f32, f32) {
    let dx = target_center.0 - from_center.0;
    let dy = target_center.1 - from_center.1;
    let length = (dx * dx + dy * dy).sqrt();
    let direction = (dx / length, dy / length);
    let projection = |point: (f32, f32)| {
        (point.0 - from_center.0) * direction.0 + (point.1 - from_center.1) * direction.1
    };
    let min_projection = polygon
        .iter()
        .copied()
        .map(projection)
        .fold(f32::INFINITY, f32::min);
    let max_projection = polygon
        .iter()
        .copied()
        .map(projection)
        .fold(f32::NEG_INFINITY, f32::max);
    let half_extent = target_corners
        .iter()
        .map(|corner| {
            (corner.0 - target_center.0) * direction.0 + (corner.1 - target_center.1) * direction.1
        })
        .fold(0.0f32, f32::max);
    (
        (max_projection - half_extent) / length,
        (min_projection + half_extent) / length,
    )
}

#[test]
fn single_cell_moves_glide_without_a_trail_and_settle_at_cursor_duration() {
    for (row, column) in [(0, 1), (1, 0)] {
        let mut state = SmoothCursor::new(config(SmoothCursorMode::On, true));
        let start = Instant::now();
        state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
        let move_now = start + Duration::from_millis(10);
        let first = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now,
            ))
            .expect("a one-cell move still glides");
        assert!(first.trail.is_none());

        let mid = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(40),
            ))
            .expect("the one-cell glide is live halfway");
        assert!(
            mid.trail.is_none(),
            "a one-cell move stays below the trail distance threshold"
        );
        assert!(mid.rect.x > 0.0 || mid.rect.y > 0.0);

        assert!(
            state
                .update(request(
                    Some(cursor(row, column, 1, CursorShape::Block)),
                    move_now + CURSOR_DURATION,
                ))
                .is_none(),
            "an inactive trail settles at CURSOR_DURATION"
        );
        assert!(!state.is_animating());
    }
}

#[test]
fn multi_cell_moves_emit_an_elastic_fading_trail_and_settle_at_trail_slow_duration() {
    for (row, column) in [(0, 3), (3, 0), (3, 3)] {
        let mut state = SmoothCursor::new(config(SmoothCursorMode::On, true));
        let start = Instant::now();
        state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
        let move_now = start + Duration::from_millis(10);
        let first = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now,
            ))
            .expect("the move starts an animation");
        assert!(first.trail.is_none(), "a fresh move has no separation yet");

        let early = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(40),
            ))
            .expect("the trail animation is live");
        let trail = early.trail.expect("the trail is painted");
        assert!(trail.polygon.len() >= 3);
        assert!(trail.opacity > 0.0 && trail.opacity <= 0.62);

        let target_center = (column as f32 * 8.0 + 4.0, row as f32 * 16.0 + 8.0);
        let target_corners = [
            (target_center.0 - 4.0, target_center.1 - 8.0),
            (target_center.0 + 4.0, target_center.1 - 8.0),
            (target_center.0 + 4.0, target_center.1 + 8.0),
            (target_center.0 - 4.0, target_center.1 + 8.0),
        ];
        let (leading, trailing) =
            trail_extent_fractions(&trail.polygon, (4.0, 8.0), target_center, target_corners);
        assert!(
            leading > trailing,
            "leading corners advance faster than trailing corners"
        );
        assert!(
            (leading - 0.875).abs() < 0.02,
            "leading corners follow the cursor glide"
        );
        assert!(
            (trailing - 0.488).abs() < 0.02,
            "trailing corners follow the slower trail duration"
        );

        let mid = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(80),
            ))
            .expect("the trail is still fading");
        let mid_opacity = mid.trail.expect("the mid trail is painted").opacity;
        let late = state
            .update(request(
                Some(cursor(row, column, 1, CursorShape::Block)),
                move_now + Duration::from_millis(120),
            ))
            .expect("the trail is still fading late");
        let late_opacity = late.trail.expect("the late trail is painted").opacity;
        assert!(trail.opacity > mid_opacity && mid_opacity > late_opacity);
        assert!(mid_opacity > 0.0 && mid_opacity <= 0.62);

        let just_before = state.update(request(
            Some(cursor(row, column, 1, CursorShape::Block)),
            move_now + TRAIL_SLOW_DURATION - Duration::from_millis(1),
        ));
        assert!(just_before.is_some(), "the active trail still holds frames");
        assert!(
            state
                .update(request(
                    Some(cursor(row, column, 1, CursorShape::Block)),
                    move_now + TRAIL_SLOW_DURATION,
                ))
                .is_none(),
            "the active trail settles at TRAIL_SLOW_DURATION"
        );
        assert!(!state.is_animating());
    }
}

#[test]
fn rapid_mid_flight_retargeting_activates_the_trail_and_keeps_corners_continuous() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, true));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
    let first_now = start + Duration::from_millis(10);
    state
        .update(request(
            Some(cursor(0, 1, 1, CursorShape::Block)),
            first_now,
        ))
        .expect("the first one-cell move animates");
    let mid_now = first_now + Duration::from_millis(10);
    let mid = state
        .update(request(Some(cursor(0, 1, 1, CursorShape::Block)), mid_now))
        .expect("the one-cell glide is live at the midpoint");
    assert!(mid.trail.is_none());

    let retargeted = state
        .update(request(Some(cursor(0, 2, 1, CursorShape::Block)), mid_now))
        .expect("retargeting continues");
    assert_eq!(retargeted.rect, mid.rect);
    let activated = retargeted
        .trail
        .expect("the accumulated separation activates the trail");
    assert!(activated.polygon.len() >= 3);
    assert!(activated.opacity > 0.0 && activated.opacity <= 0.62);

    let later_now = mid_now + Duration::from_millis(10);
    let before = state
        .update(request(
            Some(cursor(0, 2, 1, CursorShape::Block)),
            later_now,
        ))
        .expect("the active trail continues");
    let before_polygon = before
        .trail
        .as_ref()
        .expect("the active trail is painted")
        .polygon
        .clone();
    let retargeted_again = state
        .update(request(
            Some(cursor(0, 3, 1, CursorShape::Block)),
            later_now,
        ))
        .expect("another one-cell retarget continues");
    assert_eq!(retargeted_again.rect, before.rect);
    let after_polygon = retargeted_again
        .trail
        .as_ref()
        .expect("the active trail stays visible across retargeting")
        .polygon
        .clone();
    assert_eq!(
        after_polygon, before_polygon,
        "the hull corners are continuous across a retarget"
    );
}

#[test]
fn transient_hide_within_window_preserves_the_anchor_and_glides_on_reappearance() {
    for hidden in [None, Some(CursorShape::Hidden)] {
        let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
        let start = Instant::now();
        state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
        let hide_now = start + Duration::from_millis(10);
        let hidden_cursor = hidden.map(|shape| cursor(0, 0, 1, shape));
        assert!(state.update(request(hidden_cursor, hide_now)).is_none());
        assert!(!state.is_animating());

        let show_now = hide_now + TRANSIENT_HIDE_WINDOW;
        let shown = state
            .update(request(Some(cursor(0, 3, 1, CursorShape::Block)), show_now))
            .expect("a brief hide still glides on reappearance");
        assert_eq!(
            shown.rect,
            CursorRect {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 16.0,
            }
        );
        let mid = state
            .update(request(
                Some(cursor(0, 3, 1, CursorShape::Block)),
                show_now + Duration::from_millis(40),
            ))
            .expect("the reappearance glide is live");
        assert_eq!(mid.rect.x, 21.0);
    }
}

#[test]
fn hide_longer_than_the_window_snaps_and_updates_the_anchor() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, true));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
    let hide_now = start + Duration::from_millis(10);
    assert!(state.update(request(None, hide_now)).is_none());
    let repeated_hide = hide_now + Duration::from_millis(60);
    assert!(
        state
            .update(request(
                Some(cursor(0, 0, 1, CursorShape::Hidden)),
                repeated_hide,
            ))
            .is_none()
    );
    let show_now = hide_now + TRANSIENT_HIDE_WINDOW + Duration::from_millis(1);
    assert!(
        state
            .update(request(Some(cursor(0, 3, 1, CursorShape::Block)), show_now,))
            .is_none(),
        "a long hide snaps instead of gliding from the stale anchor"
    );
    assert!(!state.is_animating());

    let moved = state
        .update(request(
            Some(cursor(0, 4, 1, CursorShape::Block)),
            show_now + Duration::from_millis(10),
        ))
        .expect("the anchor was updated to the snapped cursor");
    assert_eq!(
        moved.rect,
        CursorRect {
            x: 24.0,
            y: 0.0,
            width: 8.0,
            height: 16.0,
        }
    );
}

#[test]
fn transient_hide_across_an_alt_screen_change_still_snaps() {
    let mut state = SmoothCursor::new(config(SmoothCursorMode::On, false));
    let start = Instant::now();
    state.update(request(Some(cursor(0, 0, 1, CursorShape::Block)), start));
    let hide_now = start + Duration::from_millis(10);
    assert!(state.update(request(None, hide_now)).is_none());
    let mut show = request(
        Some(cursor(0, 3, 1, CursorShape::Block)),
        hide_now + Duration::from_millis(10),
    );
    show.alt_screen = true;
    assert!(
        state.update(show).is_none(),
        "an alt screen change during a hide still snaps"
    );
    assert!(!state.is_animating());
}
