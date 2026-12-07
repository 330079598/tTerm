use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Bounds, Context, Hsla, IntoElement, ParentElement as _, Pixels, Render, Rgba, TestAppContext,
    Window, point, px, rgb, size,
};

use super::geometry::{Affine, CrabGeometry, CrabSize, Side};
use super::motion::{Phases, pose};
use super::{CrabMotion, SMALL_BELOW, crab, crab_width, figure};

/// The box a crab of `height` fills, placed at the origin.
fn bounds(height: f32) -> Bounds<Pixels> {
    let width = crab_width(height);
    Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
}

fn geometry(height: f32) -> CrabGeometry {
    CrabGeometry::new(CrabSize::for_height(height), bounds(height))
}

/// A length in points, for the assertions below.
fn value(length: Pixels) -> f32 {
    f32::from(length)
}

/// The 8-bit channels a colour quantizes to, which an HSL round trip moves by
/// up to one step.
fn channels(color: Hsla) -> [u8; 4] {
    let color = Rgba::from(color);
    [color.r, color.g, color.b, color.a]
        .map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Whether a painted colour is `hex` to within one 8-bit step per channel.
fn same_color(seen: Hsla, hex: u32) -> bool {
    let wanted = channels(Hsla::from(rgb(hex)));
    channels(seen)
        .iter()
        .zip(wanted)
        .all(|(seen, wanted)| seen.abs_diff(wanted) <= 1)
}

fn count_of(shapes: &[crate::components::paint::Shape], hex: u32) -> usize {
    shapes
        .iter()
        .filter(|shape| same_color(shape.color, hex))
        .count()
}

fn shapes_of(
    height: f32,
    motion: CrabMotion,
    phases: Phases,
) -> Vec<crate::components::paint::Shape> {
    figure::shapes(&geometry(height), motion, phases)
}

#[test]
fn a_transform_turns_clockwise_about_its_pivot() {
    let turn = Affine::rotate((10.0, 10.0), 90.0);
    // A quarter turn clockwise takes the point above the pivot to its right.
    let (x, y) = turn.apply((10.0, 0.0));
    assert!((x - 20.0).abs() < 1e-4, "x = {x}");
    assert!((y - 10.0).abs() < 1e-4, "y = {y}");
    assert_eq!(turn.apply((10.0, 10.0)), (10.0, 10.0));
    assert_eq!(Affine::IDENTITY.apply((3.0, 4.0)), (3.0, 4.0));
}

#[test]
fn a_child_transform_composes_inside_its_parent() {
    // A jaw turned about its hinge inside a claw turned about the shoulder.
    let hinge = Affine::rotate((0.0, 10.0), 30.0);
    let shoulder = Affine::rotate((10.0, 10.0), -20.0);
    let composed = hinge.then(shoulder);
    let at = (4.0, 6.0);
    let expected = shoulder.apply(hinge.apply(at));
    let actual = composed.apply(at);
    assert!((actual.0 - expected.0).abs() < 1e-4);
    assert!((actual.1 - expected.1).abs() < 1e-4);
}

#[test]
fn a_scale_squashes_about_its_pivot_only() {
    let blink = Affine::scale_y((120.0, 56.0), 0.1);
    assert_eq!(blink.apply((120.0, 56.0)), (120.0, 56.0));
    let (x, y) = blink.apply((100.0, 64.0));
    assert_eq!(x, 100.0);
    assert!((y - 56.8).abs() < 1e-4);
    // The translation layer moves both axes.
    let moved = Affine::translate(2.0, -3.0).apply((1.0, 1.0));
    assert_eq!(moved, (3.0, -2.0));
}

#[test]
fn the_drawing_fills_the_element_box() {
    let full = geometry(176.0);
    let top_left = full.part(Side::Left, Affine::IDENTITY).point((0.0, 24.0));
    assert!(value(top_left.x).abs() < 1e-4);
    assert!(value(top_left.y).abs() < 1e-4);
    let bottom_right = full
        .part(Side::Left, Affine::IDENTITY)
        .point((240.0, 200.0));
    assert!((value(bottom_right.x) - 240.0).abs() < 1e-4);
    assert!((value(bottom_right.y) - 176.0).abs() < 1e-4);

    let small = geometry(18.0);
    let at = small.part(Side::Left, Affine::IDENTITY);
    assert_eq!(at.point((0.0, 0.0)), point(px(0.0), px(0.0)));
    let corner = at.point((28.0, 18.0));
    assert!((value(corner.x) - 28.0).abs() < 1e-4);
    assert!((value(corner.y) - 18.0).abs() < 1e-4);
}

#[test]
fn the_right_side_mirrors_across_the_drawing() {
    let full = geometry(176.0);
    let left = full.part(Side::Left, Affine::IDENTITY).point((44.0, 142.0));
    let right = full
        .part(Side::Right, Affine::IDENTITY)
        .point((44.0, 142.0));
    assert!((value(left.x) - 44.0).abs() < 1e-4);
    assert!((value(right.x) - 196.0).abs() < 1e-4);
    assert_eq!(left.y, right.y);

    let small = geometry(18.0);
    let left = small.part(Side::Left, Affine::IDENTITY).point((5.0, 12.5));
    let right = small.part(Side::Right, Affine::IDENTITY).point((5.0, 12.5));
    assert!((value(right.x) - 23.0).abs() < 1e-4);
    assert_eq!(left.y, right.y);
}

#[test]
fn a_bob_shifts_every_part_down_by_its_fraction() {
    let still = geometry(176.0);
    let bobbing = still.with_bob(0.011);
    let at = (76.0, 142.0);
    let before = still.part(Side::Left, Affine::IDENTITY).point(at);
    let after = bobbing.part(Side::Left, Affine::IDENTITY).point(at);
    assert_eq!(before.x, after.x);
    assert!((value(after.y) - value(before.y) - 176.0 * 0.011).abs() < 1e-3);
}

#[test]
fn the_size_switches_at_the_documented_height() {
    assert_eq!(CrabSize::for_height(SMALL_BELOW - 0.1), CrabSize::Small);
    assert_eq!(CrabSize::for_height(SMALL_BELOW), CrabSize::Full);
    // The width is the drawing's ratio rounded to whole points.
    assert_eq!(crab_width(18.0), 28.0);
    assert_eq!(crab_width(32.0), 44.0);
    assert_eq!(crab_width(176.0), 240.0);
    // A degenerate height still gives a drawable element.
    assert!(crab_width(0.0) > 0.0);
    assert!(crab_width(-5.0) > 0.0);
}

#[test]
fn a_full_crab_draws_the_whole_palette() {
    let shapes = shapes_of(176.0, CrabMotion::Pinch, Phases::rest());
    // Two claws of arm, jaws and outline, the shell, and both eyes.
    assert!(shapes.len() > 40, "only {} shapes", shapes.len());
    for hex in [0xfff4dc, 0xffc23d, 0x2b2752, 0xff7059, 0x1f1a33, 0xffffff] {
        assert!(
            count_of(&shapes, hex) > 0,
            "the drawing never uses #{hex:06x}"
        );
    }
    // Two eyes: a white disc and a white glint on each pupil.
    assert_eq!(count_of(&shapes, 0xffffff), 4);
}

#[test]
fn a_small_crab_draws_its_own_simpler_parts() {
    let small = shapes_of(18.0, CrabMotion::Pinch, Phases::rest());
    let full = shapes_of(176.0, CrabMotion::Pinch, Phases::rest());
    assert!(
        small.len() < full.len(),
        "{} vs {}",
        small.len(),
        full.len()
    );
    for hex in [0xfff4dc, 0xffc23d, 0x2b2752, 0xff7059, 0x1f1a33, 0xffffff] {
        assert!(
            count_of(&small, hex) > 0,
            "the drawing never uses #{hex:06x}"
        );
    }
    // The small drawing has no amber bar under its screen, so it paints fewer
    // amber shapes than the full one.
    assert!(count_of(&small, 0xffc23d) < count_of(&full, 0xffc23d));
}

/// The first shape painted in `hex`, which is the one the SVGs draw first.
fn first_with_color(
    shapes: &[crate::components::paint::Shape],
    hex: u32,
) -> &crate::components::paint::Shape {
    shapes
        .iter()
        .find(|shape| same_color(shape.color, hex))
        .unwrap_or_else(|| panic!("the drawing never uses #{hex:06x}"))
}

/// The bounds of a shape, as `(x, y, width, height)` in points.
fn frame(shape: &crate::components::paint::Shape) -> (f32, f32, f32, f32) {
    let frame = shape.path.bounds;
    (
        value(frame.origin.x),
        value(frame.origin.y),
        value(frame.size.width),
        value(frame.size.height),
    )
}

#[test]
fn the_shell_and_the_eyes_land_where_the_svgs_put_them() {
    let shapes = shapes_of(176.0, CrabMotion::Pinch, Phases::rest());
    // The cream shell is `rect x=70 y=68 width=100 height=98` of a viewBox
    // that starts at y = 24.
    let (x, y, width, height) = frame(first_with_color(&shapes, 0xfff4dc));
    assert!((x - 70.0).abs() < 0.5, "x = {x}");
    assert!((y - 44.0).abs() < 0.5, "y = {y}");
    assert!((width - 100.0).abs() < 0.5, "width = {width}");
    assert!((height - 98.0).abs() < 0.5, "height = {height}");
    // The first white shape is the left eye: `circle cx=100 cy=56 r=15`.
    let (x, y, width, height) = frame(first_with_color(&shapes, 0xffffff));
    assert!((x - 85.0).abs() < 0.5, "x = {x}");
    assert!((y - 17.0).abs() < 0.5, "y = {y}");
    assert!((width - 30.0).abs() < 0.5, "width = {width}");
    assert!((height - 30.0).abs() < 0.5, "height = {height}");

    // The small drawing places the same parts in its own 28 by 18 units.
    let shapes = shapes_of(18.0, CrabMotion::Pinch, Phases::rest());
    let (x, y, width, height) = frame(first_with_color(&shapes, 0xfff4dc));
    assert!((x - 8.2).abs() < 0.2, "x = {x}");
    assert!((y - 4.2).abs() < 0.2, "y = {y}");
    assert!((width - 11.6).abs() < 0.2, "width = {width}");
    assert!((height - 12.6).abs() < 0.2, "height = {height}");
    let (x, y, width, _) = frame(first_with_color(&shapes, 0xffffff));
    assert!((x - 8.9).abs() < 0.2, "x = {x}");
    assert!((y - 0.9).abs() < 0.2, "y = {y}");
    assert!((width - 5.0).abs() < 0.2, "width = {width}");
}

#[test]
fn every_shape_is_inside_the_element_box() {
    let boxed = bounds(8.0);
    for shape in shapes_of(8.0, CrabMotion::Pinch, Phases::rest()) {
        let frame = shape.path.bounds;
        assert!(
            value(frame.origin.x) >= -1.0 && value(frame.origin.y) >= -1.0,
            "shape starts outside the box: {frame:?}"
        );
        assert!(
            value(frame.origin.x) + value(frame.size.width) <= value(boxed.size.width) + 1.0,
            "shape leaves the box: {frame:?}"
        );
        assert!(
            value(frame.origin.y) + value(frame.size.height) <= value(boxed.size.height) + 1.0,
            "shape leaves the box: {frame:?}"
        );
    }
}

#[test]
fn only_a_knock_on_impact_shows_the_amber_lines() {
    let resting = shapes_of(176.0, CrabMotion::Knock, Phases::rest());
    let amber_at_rest = count_of(&resting, 0xffc23d);
    let impact = shapes_of(
        176.0,
        CrabMotion::Knock,
        Phases {
            main: 0.21 / 3.0,
            blink: 0.0,
            gaze: 0.0,
        },
    );
    assert!(
        count_of(&impact, 0xffc23d) > amber_at_rest,
        "the impact throws no amber lines"
    );
    // A pinching crab never shows them.
    let pinch = shapes_of(176.0, CrabMotion::Pinch, Phases::rest());
    assert_eq!(count_of(&pinch, 0xffc23d), amber_at_rest);
}

#[test]
fn the_bob_moves_the_drawn_shapes_down() {
    let still = shapes_of(176.0, CrabMotion::Pinch, Phases::rest());
    let bobbing = shapes_of(
        176.0,
        CrabMotion::Pinch,
        Phases {
            main: 0.5,
            blink: 0.0,
            gaze: 0.0,
        },
    );
    assert_eq!(still.len(), bobbing.len());
    let muted = pose(CrabMotion::Pinch, CrabSize::Full, Phases::rest());
    let moving = pose(
        CrabMotion::Pinch,
        CrabSize::Full,
        Phases {
            main: 0.5,
            blink: 0.0,
            gaze: 0.0,
        },
    );
    assert!(moving.bob > muted.bob);
    let before = value(still[0].path.bounds.origin.y);
    let after = value(bobbing[0].path.bounds.origin.y);
    assert!(
        after > before,
        "the figure did not bob: {after} vs {before}"
    );
}

#[test]
fn every_palette_colour_is_opaque() {
    for shape in shapes_of(18.0, CrabMotion::Pinch, Phases::rest()) {
        assert_eq!(channels(shape.color)[3], 255);
    }
}

#[test]
fn the_motion_ids_round_trip() {
    assert_eq!(CrabMotion::from_id("pinch"), CrabMotion::Pinch);
    assert_eq!(CrabMotion::from_id("knock"), CrabMotion::Knock);
    assert_eq!(CrabMotion::from_id("bounce"), CrabMotion::Pinch);
    assert_eq!(CrabMotion::Pinch.as_str(), "pinch");
    assert_eq!(CrabMotion::Knock.as_str(), "knock");
}

/// A window that draws one crab, for the render tests.
struct CrabProbe {
    motion: CrabMotion,
    height: f32,
}

impl Render for CrabProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crab("probe-crab", self.motion, self.height)
    }
}

#[gpui_kit::test]
fn a_pinching_crab_keeps_asking_for_frames(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: CrabMotion::Pinch,
        height: 18.0,
    });
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(scheduled > 0, "a pinch scheduled no animation frame");
}

#[gpui_kit::test]
fn a_knock_stops_asking_for_frames_once_it_has_played(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: CrabMotion::Knock,
        height: 18.0,
    });
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.update(|window, cx| window.simulate_next_frame(cx)) > 0);
    // The last of the clocks runs for 4.2 s at this size; after it, a waiting
    // crab must not keep the window drawing frames.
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
    assert_eq!(scheduled, 0, "a finished knock still scheduled frames");
}

#[gpui_kit::test]
fn a_crab_under_reduced_motion_is_still_and_schedules_nothing(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });
    let (_, visual) = cx.add_window_view(|_, _| CrabProbe {
        motion: CrabMotion::Pinch,
        height: 40.0,
    });
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert_eq!(scheduled, 0, "a still crab scheduled an animation frame");
}

#[gpui_kit::test]
fn two_crabs_animate_independently(cx: &mut TestAppContext) {
    struct Two;

    impl Render for Two {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui_kit::div()
                .child(crab("left-crab", CrabMotion::Pinch, 18.0))
                .child(crab("right-crab", CrabMotion::Knock, 18.0))
        }
    }

    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| Two);
    visual.update(|window, cx| window.render_frame(cx));
    let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
    // Both crabs spawn their own animation elements: the pinch keeps two
    // clocks running and the knock two more until it settles.
    assert!(scheduled > 1, "only {scheduled} animation frames scheduled");
}
