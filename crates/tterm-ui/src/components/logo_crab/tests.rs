use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Context, Hsla, IntoElement, ParentElement as _, Pixels, Render, TestAppContext, Window,
    point, px, size,
};

use super::motion::{
    BLINK_SECONDS, CURSOR_SECONDS, Phases, Slot, TYPE_SECONDS, WAVE_ROUNDS, WAVE_SECONDS, clocks,
    phases_at, pose,
};
use super::{
    LOGO_CRAB_RATIO, LogoCrabLayout, LogoCrabMotion, LogoCrabStill, PUPILS_FROM, figure, logo_crab,
    logo_crab_duration, logo_crab_width,
};
use crate::components::paint::Shape;

/// The box a crab of `height` fills, placed at the origin.
fn bounds(height: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(logo_crab_width(height)), px(height)),
    )
}

fn tint() -> Hsla {
    gpui_kit::red()
}

fn phases(main: f32, blink: f32) -> Phases {
    Phases { main, blink }
}

fn shapes_at(height: f32, motion: LogoCrabMotion, phases: Phases) -> Vec<Shape> {
    let pupils = height >= PUPILS_FROM;
    figure::shapes(bounds(height), &pose(motion, phases), pupils, tint())
}

/// The box around every shape, as `(left, top, right, bottom)` in points.
fn extent(shapes: &[Shape]) -> (f32, f32, f32, f32) {
    shapes.iter().map(Shape::bounds).fold(
        (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
        |(left, top, right, bottom), bounds| {
            let x = f32::from(bounds.origin.x);
            let y = f32::from(bounds.origin.y);
            (
                left.min(x),
                top.min(y),
                right.max(x + f32::from(bounds.size.width)),
                bottom.max(y + f32::from(bounds.size.height)),
            )
        },
    )
}

#[test]
fn the_crab_is_wider_than_it_is_tall() {
    assert_eq!(logo_crab_width(18.0), 27.0);
    assert_eq!(logo_crab_width(0.0), logo_crab_width(1.0));
}

#[test]
fn a_resting_crab_fills_its_box_and_is_symmetric() {
    for height in [18.0, 40.0] {
        let (left, top, right, bottom) =
            extent(&shapes_at(height, LogoCrabMotion::Type, Phases::rest()));
        let width = logo_crab_width(height);
        assert!(left >= -0.01 && top >= -0.01, "{height}: {left}, {top}");
        assert!(right <= width + 0.01 && bottom <= height + 0.01);
        // The right half mirrors the left across the middle of the box.
        let centre = (left + right) / 2.0;
        assert!((centre - width / 2.0).abs() < 0.05, "{height}: {centre}");
    }
}

#[test]
fn every_shape_is_painted_in_the_badge_colour() {
    for shape in shapes_at(18.0, LogoCrabMotion::Wave, phases(0.03, 0.0)) {
        assert_eq!(shape.color, tint());
        assert!(shape.curve_count() > 0, "a part tessellated to nothing");
    }
}

#[test]
fn the_lit_cursor_is_cut_out_of_the_body() {
    let lit = shapes_at(18.0, LogoCrabMotion::Type, phases(0.1, 0.0));
    let dark = shapes_at(18.0, LogoCrabMotion::Type, phases(0.6, 0.0));
    let body = |shapes: &[Shape]| shapes.last().map_or(0, Shape::curve_count);
    assert!(
        body(&lit) > body(&dark),
        "the cursor did not change the body"
    );
}

#[test]
fn pupils_are_cut_out_only_from_their_height_up() {
    // The second shape is the left eye, after its stalk.
    let eye =
        |height: f32| shapes_at(height, LogoCrabMotion::Type, Phases::rest())[1].curve_count();
    assert!(eye(PUPILS_FROM) > eye(PUPILS_FROM - 1.0));
}

#[test]
fn typing_taps_one_claw_and_then_the_other() {
    let left_tap = pose(LogoCrabMotion::Type, phases(0.12, 0.0));
    assert!(left_tap.arm[0] < -13.0, "{:?}", left_tap.arm);
    assert_eq!(left_tap.arm[1], 0.0);
    let right_tap = pose(LogoCrabMotion::Type, phases(0.62, 0.0));
    assert!(right_tap.arm[1] < -13.0, "{:?}", right_tap.arm);
    assert_eq!(right_tap.arm[0], 0.0);
    // The body dips with both taps, and the cursor is lit for half the cycle.
    assert!(left_tap.bob > 0.0 && right_tap.bob > 0.0);
    assert!(left_tap.cursor && !right_tap.cursor);
}

#[test]
fn a_wave_raises_both_claws_and_rests_at_either_end() {
    let start = pose(LogoCrabMotion::Wave, Phases::rest());
    let finished = pose(LogoCrabMotion::Wave, phases(1.0, 1.0));
    for rest in [start, finished] {
        assert_eq!(rest.arm, [0.0, 0.0]);
        assert_eq!(rest.jaw, [0.0, 0.0]);
        assert_eq!(rest.bob, 0.0);
        assert_eq!(rest.blink, 1.0);
        assert!(rest.cursor, "a resting crab shows its cursor");
    }
    let raised = pose(LogoCrabMotion::Wave, phases(0.09 / WAVE_ROUNDS, 0.0));
    assert!((raised.arm[0] - 16.0).abs() < 1e-3);
    assert_eq!(raised.arm[0], raised.arm[1]);
    assert!(raised.bob < 0.0, "the crab hops up while it waves");
    // Each round repeats: the second round is the same pose.
    let second = pose(
        LogoCrabMotion::Wave,
        phases((1.0 + 0.09) / WAVE_ROUNDS, 0.0),
    );
    assert!((second.arm[0] - raised.arm[0]).abs() < 1e-3);
}

#[test]
fn a_waving_cursor_blinks_at_a_terminal_rate() {
    let total = WAVE_SECONDS * WAVE_ROUNDS;
    let at = |seconds: f32| pose(LogoCrabMotion::Wave, phases(seconds / total, 0.0)).cursor;
    assert!(at(0.1));
    assert!(!at(CURSOR_SECONDS * 0.75));
    assert!(at(CURSOR_SECONDS * 1.25));
}

#[test]
fn the_eyes_blink_near_the_end_of_their_cycle() {
    let open = pose(LogoCrabMotion::Type, phases(0.0, 0.5));
    let shut = pose(LogoCrabMotion::Type, phases(0.0, 0.955));
    assert_eq!(open.blink, 1.0);
    assert!((shut.blink - 0.12).abs() < 1e-4);
}

#[test]
fn the_clocks_loop_for_typing_and_stop_after_waving() {
    let [main, blink] = clocks(LogoCrabMotion::Type);
    assert!((main.seconds - TYPE_SECONDS).abs() < 1e-5 && main.repeats);
    assert!((blink.seconds - BLINK_SECONDS).abs() < 1e-5 && blink.repeats);
    let [main, blink] = clocks(LogoCrabMotion::Wave);
    assert!((main.seconds - 4.8).abs() < 1e-5 && !main.repeats);
    assert!(!blink.repeats);
    let names: Vec<_> = Slot::ALL.iter().map(|slot| slot.name()).collect();
    assert_eq!(names, ["main", "blink"]);
}

#[test]
fn each_slot_writes_only_its_own_phase() {
    let mut written = Phases::rest();
    written.set(Slot::Main, 0.25);
    assert_eq!(written, phases(0.25, 0.0));
    written.set(Slot::Blink, 0.75);
    assert_eq!(written, phases(0.25, 0.75));
}

#[test]
fn only_the_wave_has_an_end() {
    assert_eq!(logo_crab_duration(LogoCrabMotion::Type), None);
    let wave = logo_crab_duration(LogoCrabMotion::Wave).expect("a wave ends");
    assert!((wave - WAVE_SECONDS * WAVE_ROUNDS).abs() < 1e-5);
}

#[test]
fn a_still_samples_looping_and_one_shot_clocks() {
    let looped = phases_at(LogoCrabMotion::Type, TYPE_SECONDS * 2.25);
    assert!((looped.main - 0.25).abs() < 1e-4, "{looped:?}");
    let held = phases_at(LogoCrabMotion::Wave, 60.0);
    assert_eq!(held, phases(1.0, 1.0));
    assert_eq!(phases_at(LogoCrabMotion::Type, -1.0), Phases::rest());
}

#[test]
fn a_still_fills_a_box_one_high_and_ratio_wide() {
    let rest = LogoCrabLayout::WIDE.rest(false);
    assert_eq!(rest.ratio, LOGO_CRAB_RATIO);
    let points: Vec<[f32; 2]> = rest.parts.iter().flatten().flatten().copied().collect();
    assert!(!points.is_empty());
    for [x, y] in &points {
        assert!((-0.01..=LOGO_CRAB_RATIO + 0.01).contains(x), "x {x}");
        assert!((-0.01..=1.01).contains(y), "y {y}");
    }
    // The crab is symmetric about the middle of the box.
    let (left, right) = points.iter().fold((f32::MAX, f32::MIN), |(l, r), [x, _]| {
        (l.min(*x), r.max(*x))
    });
    assert!(((left + right) / 2.0 - LOGO_CRAB_RATIO / 2.0).abs() < 1e-3);
}

#[test]
fn a_finished_wave_and_the_rest_pose_are_the_same_still() {
    let wave = logo_crab_duration(LogoCrabMotion::Wave).unwrap_or_default();
    // Mid-wave the crab has hopped above its resting place.
    let top = |still: &LogoCrabStill| {
        still
            .parts
            .iter()
            .flatten()
            .flatten()
            .fold(f32::MAX, |top, [_, y]| top.min(*y))
    };
    for layout in [LogoCrabLayout::WIDE, LogoCrabLayout::SQUARE] {
        let rest = layout.rest(true);
        assert_eq!(layout.still(LogoCrabMotion::Wave, wave + 10.0, true), rest);
        let hop = layout.still(LogoCrabMotion::Wave, 0.08 * WAVE_SECONDS, true);
        assert!(top(&hop) < top(&rest));
    }
}

#[test]
fn a_still_has_the_same_parts_the_window_paints() {
    let rest = LogoCrabLayout::WIDE.rest(true);
    assert_eq!(
        rest.parts.len(),
        shapes_at(40.0, LogoCrabMotion::Wave, phases(1.0, 1.0)).len()
    );
}

/// A window that draws one logo crab, for the render tests.
struct CrabProbe {
    motion: LogoCrabMotion,
}

impl Render for CrabProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui_kit::div().child(logo_crab("probe-logo-crab", self.motion, 18.0, tint()))
    }
}

#[gpui_kit::test]
fn a_typing_crab_keeps_asking_for_frames(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: LogoCrabMotion::Type,
    });
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(scheduled > 0, "typing scheduled no animation frame");
}

#[gpui_kit::test]
fn a_wave_stops_asking_for_frames_once_it_has_played(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: LogoCrabMotion::Wave,
    });
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    // The longest clock is the 4.8 s wave; after it, a waiting crab must not
    // keep the window drawing frames.
    visual.update(|_, cx| {
        cx.background_executor()
            .advance_clock(std::time::Duration::from_secs(7))
    });
    // The first pass drains the frame callbacks the running animations asked
    // for before they ended; the second one has to find none.
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(scheduled, 0, "a finished wave still scheduled frames");
}

#[gpui_kit::test]
fn a_logo_crab_under_reduced_motion_is_still(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: LogoCrabMotion::Type,
    });
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(scheduled, 0, "a still crab scheduled an animation frame");
}
