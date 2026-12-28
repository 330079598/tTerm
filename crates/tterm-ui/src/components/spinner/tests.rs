use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Context, Hsla, IntoElement, Pixels, Render, TestAppContext, Window, point, px, size,
};

use super::*;
use crate::components::keyframes::wrap;
use crate::components::paint::Shape;

/// A spinner box of `side` points at the origin.
fn boxed(side: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(0.0), px(0.0)), size(px(side), px(side)))
}

fn tint() -> Hsla {
    gpui_kit::black()
}

/// Whether `inner` lies within `outer`, allowing for the slack between an arc
/// and the curve it tessellates.
fn within(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    let slack = 0.05;
    let (left, top) = (f32::from(outer.origin.x), f32::from(outer.origin.y));
    let (right, bottom) = (
        left + f32::from(outer.size.width),
        top + f32::from(outer.size.height),
    );
    let (inner_left, inner_top) = (f32::from(inner.origin.x), f32::from(inner.origin.y));
    let (inner_right, inner_bottom) = (
        inner_left + f32::from(inner.size.width),
        inner_top + f32::from(inner.size.height),
    );
    inner_left >= left - slack
        && inner_top >= top - slack
        && inner_right <= right + slack
        && inner_bottom <= bottom + slack
}

#[test]
fn every_style_round_trips_through_its_id() {
    assert_eq!(WorkingStyle::ALL.len(), 9);
    for style in WorkingStyle::ALL {
        assert_eq!(WorkingStyle::from_id(style.as_str()), style);
    }
    assert_eq!(WorkingStyle::from_id("bounce"), WorkingStyle::Ring);
    let ids: Vec<_> = WorkingStyle::ALL
        .iter()
        .map(|style| style.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "ring", "disc", "comet", "orbit", "pulse", "dots", "braille", "crab", "logo"
        ]
    );
}

#[test]
fn the_durations_match_the_stylesheet() {
    let expected = [
        (WorkingStyle::Ring, 0.8),
        (WorkingStyle::Disc, 1.2),
        (WorkingStyle::Comet, 0.9),
        (WorkingStyle::Orbit, 1.1),
        (WorkingStyle::Pulse, 1.4),
        (WorkingStyle::Dots, 1.0),
        (WorkingStyle::Braille, 0.8),
        (WorkingStyle::Crab, 1.2),
        (WorkingStyle::Logo, 1.2),
    ];
    for (style, seconds) in expected {
        assert!(
            (style.seconds() - seconds).abs() < 1e-5,
            "{} runs for {} s",
            style.as_str(),
            style.seconds()
        );
    }
    assert!(WorkingStyle::Crab.is_crab());
    assert!(WorkingStyle::Logo.is_crab());
    assert!(!WorkingStyle::Ring.is_crab());
}

#[test]
fn the_ring_draws_a_faint_track_and_one_lit_quarter() {
    let shapes = mark_shapes(boxed(16.0), WorkingStyle::Ring, 0.0, tint());
    assert_eq!(shapes.len(), 2);
    // The faint track is drawn at 22 % and the lit arc solid.
    assert!(shapes[0].color.a < 0.25);
    assert_eq!(shapes[1].color.a, 1.0);
    // The track is the element's own border, so it stays inside the box.
    let track = shapes[0].bounds();
    assert!(
        f32::from(track.origin.x) >= -0.5,
        "the track starts at {}",
        f32::from(track.origin.x)
    );
    assert!(
        f32::from(track.size.width) <= 16.5,
        "the track is {} wide",
        f32::from(track.size.width)
    );
    // The lit arc rides the track rather than a ring of its own.
    let arc = shapes[1].bounds();
    assert!(within(track, arc), "the arc leaves the track");
    // At rest the lit quarter is the top border, above the centre: the whole
    // sweep stays in the top half rather than only its centre.
    assert!(
        f32::from(arc.center().y) < 8.0,
        "the arc rests at {}",
        f32::from(arc.center().y)
    );
    assert!(
        f32::from(arc.origin.y) + f32::from(arc.size.height) < 8.0,
        "the arc is not the top quarter"
    );
    // A quarter turn later the lit arc has moved, so the shapes still cover
    // the same area but not the same place.
    let turned = mark_shapes(boxed(16.0), WorkingStyle::Ring, 0.25, tint());
    assert_ne!(arc.origin, turned[1].bounds().origin);
}

#[test]
fn the_disc_draws_a_faint_circle_under_a_half_disc() {
    let shapes = mark_shapes(boxed(16.0), WorkingStyle::Disc, 0.0, tint());
    assert_eq!(shapes.len(), 2);
    assert!(shapes[0].color.a < 0.25);
    assert_eq!(shapes[1].color.a, 1.0);
}

#[test]
fn the_comet_fades_from_its_tail_to_its_head() {
    let shapes = mark_shapes(boxed(16.0), WorkingStyle::Comet, 0.0, tint());
    assert_eq!(shapes.len(), COMET_SEGMENTS);
    let alpha = |shape: &Shape| shape.color.a;
    assert!(alpha(&shapes[0]) < 0.05, "the tail is not faint");
    let head = alpha(&shapes[COMET_SEGMENTS - 1]);
    assert!(head > 0.95, "the head is not solid: {head}");
    let mut previous = 0.0;
    for shape in &shapes {
        assert!(alpha(shape) >= previous, "the tail is not monotonic");
        previous = alpha(shape);
    }
}

#[test]
fn the_comet_fills_the_band_its_mask_leaves() {
    let shapes = mark_shapes(boxed(16.0), WorkingStyle::Comet, 0.0, tint());
    // The mask shows the comet from its inner edge out to the rim, so the
    // sweep spans the whole 16 point box.
    let bounds = shapes
        .iter()
        .map(|shape| shape.bounds())
        .reduce(|all, bounds| all.union(&bounds))
        .expect("the comet has segments");
    let left = f32::from(bounds.origin.x);
    let right = left + f32::from(bounds.size.width);
    assert!(left <= 1.0, "the comet starts at {left}");
    assert!(right >= 15.0, "the comet ends at {right}");
}

#[test]
fn the_orbit_draws_a_faint_centre_and_a_satellite_on_the_rim() {
    let shapes = mark_shapes(boxed(16.0), WorkingStyle::Orbit, 0.0, tint());
    assert_eq!(shapes.len(), 2);
    assert!(shapes[0].color.a < 0.25);
    // At phase 0 the satellite sits at twelve o'clock, above the centre.
    let centre = shapes[0].bounds().center();
    let satellite = shapes[1].bounds().center();
    assert!(f32::from(satellite.y) < f32::from(centre.y));
    assert!((f32::from(satellite.x) - f32::from(centre.x)).abs() < 0.5);
}

#[test]
fn the_pulse_breaths_between_its_two_ends() {
    let small = mark_shapes(boxed(16.0), WorkingStyle::Pulse, 0.0, tint());
    let large = mark_shapes(boxed(16.0), WorkingStyle::Pulse, 0.5, tint());
    assert_eq!(small.len(), 1);
    assert_eq!(large.len(), 1);
    assert!(small[0].color.a < 0.5);
    assert!((large[0].color.a - 1.0).abs() < 1e-4);
    assert!(large[0].bounds().size.width > small[0].bounds().size.width);
}

#[test]
fn the_dots_bounce_in_turn() {
    let shapes = dot_shapes(boxed(16.0), 0.3, tint());
    assert_eq!(shapes.len(), 3);
    // The first dot is at the top of its bounce while the others lag behind,
    // so their heights differ.
    let heights: Vec<f32> = shapes
        .iter()
        .map(|shape| f32::from(shape.bounds().origin.y))
        .collect();
    assert!(heights[0] < heights[1], "{heights:?}");
    assert!(heights[1] < heights[2], "{heights:?}");
    // Each dot is drawn a third of the row apart.
    let lefts: Vec<f32> = shapes
        .iter()
        .map(|shape| f32::from(shape.bounds().origin.x))
        .collect();
    assert!(lefts[0] < lefts[1] && lefts[1] < lefts[2], "{lefts:?}");
}

#[test]
fn the_braille_steps_through_ten_frames() {
    assert_eq!(BRAILLE.len(), 10);
    let frame = |progress: f32| {
        let index = (wrap(progress) * BRAILLE.len() as f32) as usize;
        BRAILLE[index.min(BRAILLE.len() - 1)]
    };
    assert_eq!(frame(0.0), '⠋');
    assert_eq!(frame(0.45), '⠼');
    assert_eq!(frame(0.999), '⠏');
    // A full cycle comes back to the first frame.
    assert_eq!(frame(1.0), '⠋');
}

/// A window that draws one spinner.
struct SpinnerProbe {
    style: WorkingStyle,
}

impl Render for SpinnerProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        spinner("probe-spinner", self.style, 16.0, gpui_kit::black())
    }
}

#[gpui_kit::test]
fn every_style_animates_in_a_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    for style in WorkingStyle::ALL {
        let (_, visual) = cx.add_window_view(move |_, _| SpinnerProbe { style });
        visual.update(|window, cx| window.render_frame(cx));
        let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
        assert!(
            scheduled > 0,
            "{} scheduled no animation frame",
            style.as_str()
        );
    }
}

#[gpui_kit::test]
fn a_spinner_under_reduced_motion_is_still(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    for style in WorkingStyle::ALL {
        let (_, visual) = cx.add_window_view(move |_, _| SpinnerProbe { style });
        visual.update(|window, cx| window.render_frame(cx));
        let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
        assert_eq!(scheduled, 0, "{} still animated", style.as_str());
    }
}

#[gpui_kit::test]
fn the_crab_style_draws_the_crab_and_not_a_mark(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| SpinnerProbe {
        style: WorkingStyle::Crab,
    });
    visual.update(|window, cx| window.render_frame(cx));
    // The crab's pinch runs three clocks, where a mark runs one.
    let crab_frames = visual.update(|window, cx| window.simulate_next_frame(cx));
    let (_, visual) = cx.add_window_view(|_, _| SpinnerProbe {
        style: WorkingStyle::Ring,
    });
    visual.update(|window, cx| window.render_frame(cx));
    let ring_frames = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(
        crab_frames > ring_frames,
        "crab {crab_frames} vs ring {ring_frames}"
    );
}
