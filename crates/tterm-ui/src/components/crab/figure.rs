//! The crab's parts, drawn from `src/assets/crab/*.svg`.
//!
//! Every shape here is one `<path>`, `<rect>` or `<circle>` of the source SVGs
//! mapped through the pose of the frame: the claws swing from the shoulder,
//! the jaws hinge at the bottom of the claw, the eyes blink about their own
//! line, and the pupils look around inside them. The paint order follows the
//! stacking order of `src/components/Crab/index.tsx`.

use gpui_kit::{Hsla, rgb};

use super::CrabMotion;
use super::geometry::{Affine, CrabGeometry, CrabSize, Placed, Side};
use super::motion::{self, Phases, Pose};
use crate::components::paint::Shape;

/// Where the claw swings from: the point where the arm meets the body.
const SHOULDER: (f32, f32) = (76.0, 142.0);
/// Where the jaws hinge: the bottom of the claw.
const JAW: (f32, f32) = (40.0, 143.0);
/// Where the eyes blink from, which is the middle of the full drawing.
const EYES: (f32, f32) = (CENTER, 56.0);
/// Where the small crab's claws swing from.
const SMALL_SHOULDER: (f32, f32) = (8.5, 12.5);
/// Where the small crab's eyes blink from.
const SMALL_EYES: (f32, f32) = (SMALL_CENTER, 3.4);
/// The middle of the full drawing, which the right side mirrors across.
const CENTER: f32 = 120.0;
/// The middle of the small drawing.
const SMALL_CENTER: f32 = 14.0;

/// The drawing's fixed palette, from the `fill` and `stroke` values the SVGs
/// set. The crab keeps its own colours whatever theme or spinner colour the
/// tab is drawn in, as `src/components/Crab/index.tsx` does.
struct Palette {
    /// The shell, which the amber cap and the screen sit on.
    shell: Hsla,
    /// The cap, the walk chevron and the impact lines.
    amber: Hsla,
    /// The screen in the shell.
    screen: Hsla,
    /// The claws, the arms and the body's fill.
    coral: Hsla,
    /// Every outline, and the pupils.
    outline: Hsla,
    white: Hsla,
}

impl Palette {
    fn new() -> Self {
        Self {
            shell: opaque(0xfff4dc),
            amber: opaque(0xffc23d),
            screen: opaque(0x2b2752),
            coral: opaque(0xff7059),
            outline: opaque(0x1f1a33),
            white: opaque(0xffffff),
        }
    }
}

/// One of the drawing's colours, as the SVGs write it.
fn opaque(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

/// Every shape of `motion` at `phases`, in paint order.
pub(super) fn shapes(geometry: &CrabGeometry, motion: CrabMotion, phases: Phases) -> Vec<Shape> {
    let size = geometry.size();
    let pose = motion::pose(motion, size, phases);
    let palette = Palette::new();
    let placed = geometry.with_bob(pose.bob);
    let mut shapes = Vec::new();
    for side in Side::BOTH {
        let claw = match size {
            CrabSize::Small => small_claw(&placed, &pose, &palette, side),
            CrabSize::Full => full_claw(&placed, &pose, &palette, side),
        };
        shapes.extend(claw);
    }
    shapes.extend(body(&placed, size, &palette));
    shapes.extend(eyes(&placed, size, &pose, &palette));
    shapes
}

/// The arm and the two jaws of one side, or the small drawing's whole claw.
fn full_claw(geometry: &CrabGeometry, pose: &Pose, palette: &Palette, side: Side) -> Vec<Shape> {
    let index = side.index();
    let swing = Affine::rotate(SHOULDER, pose.claw[index]);
    let arm = geometry.part(side, swing);
    let mut shapes = arm.round_line((76.0, 142.0), (44.0, 142.0), 14.0, palette.outline);
    shapes.extend(arm.round_line((76.0, 142.0), (44.0, 142.0), 8.0, palette.coral));
    let hinge = Affine::rotate(JAW, pose.jaw_outer[index]).then(swing);
    shapes.extend(jaw(
        &geometry.part(side, hinge),
        (28.5, 100.1),
        true,
        palette,
    ));
    let hinge = Affine::rotate(JAW, pose.jaw_inner[index]).then(swing);
    shapes.extend(jaw(
        &geometry.part(side, hinge),
        (51.5, 100.1),
        false,
        palette,
    ));
    if pose.hit > 0.0 {
        let flash = palette.amber.opacity(pose.hit);
        shapes.extend(hit_lines(&arm, flash, false));
    }
    shapes
}

/// One jaw: the amber-free coral wing, its outline, and a round join where the
/// arc meets the straight edge.
fn jaw(placed: &Placed<'_>, tip: (f32, f32), sweep: bool, palette: &Palette) -> Vec<Shape> {
    let fill = placed
        .fill(palette.coral)
        .move_to((40.0, 143.0))
        .arc_to(23.0, false, sweep, tip)
        .line_to((40.0, 123.9))
        .line_to((40.0, 143.0))
        .close()
        .shape();
    let outline = placed
        .stroke(6.0, palette.outline)
        .move_to((40.0, 143.0))
        .arc_to(23.0, false, sweep, tip)
        .line_to((40.0, 123.9))
        .shape();
    vec![fill, outline, placed.disc(tip, 3.0, palette.outline)]
}

/// The small drawing's single claw: a short arm and two pincers.
fn small_claw(geometry: &CrabGeometry, pose: &Pose, palette: &Palette, side: Side) -> Vec<Shape> {
    let placed = geometry.part(
        side,
        Affine::rotate(SMALL_SHOULDER, pose.claw[side.index()]),
    );
    let mut shapes = placed.round_line((9.0, 12.5), (5.0, 12.5), 3.2, palette.outline);
    shapes.extend(placed.round_line((9.0, 12.5), (5.0, 12.5), 1.2, palette.coral));
    for (tip, sweep) in [((2.3, 6.5), true), ((6.1, 6.5), false)] {
        shapes.push(
            placed
                .fill(palette.coral)
                .move_to((4.2, 13.2))
                .arc_to(3.6, false, sweep, tip)
                .line_to((4.2, 10.2))
                .line_to((4.2, 13.2))
                .close()
                .shape(),
        );
        shapes.push(
            placed
                .stroke(1.3, palette.outline)
                .move_to((4.2, 13.2))
                .arc_to(3.6, false, sweep, tip)
                .line_to((4.2, 10.2))
                .shape(),
        );
    }
    if pose.hit > 0.0 {
        let flash = palette.amber.opacity(pose.hit);
        shapes.extend(hit_lines(&placed, flash, true));
    }
    shapes
}

/// The three amber lines an impact throws off beside the claw.
fn hit_lines(placed: &Placed<'_>, color: Hsla, small: bool) -> Vec<Shape> {
    let lines: [[(f32, f32); 2]; 3] = if small {
        [
            [(1.0, 15.6), (0.2, 17.0)],
            [(4.2, 16.2), (4.2, 17.6)],
            [(7.4, 15.6), (8.2, 17.0)],
        ]
    } else {
        [
            [(20.0, 160.0), (10.0, 167.0)],
            [(40.0, 166.0), (40.0, 178.0)],
            [(60.0, 160.0), (70.0, 167.0)],
        ]
    };
    let width = if small { 1.2 } else { 5.0 };
    lines
        .iter()
        .flat_map(|[from, to]| placed.round_line(*from, *to, width, color))
        .collect()
}

/// The shell: the cream body, the amber cap over its top, the screen and the
/// chevron on it, and the amber bar under the screen.
fn body(geometry: &CrabGeometry, size: CrabSize, palette: &Palette) -> Vec<Shape> {
    let placed = geometry.part(Side::Left, Affine::IDENTITY);
    match size {
        CrabSize::Small => small_body(&placed, palette),
        CrabSize::Full => full_body(&placed, palette),
    }
}

fn full_body(placed: &Placed<'_>, palette: &Palette) -> Vec<Shape> {
    let mut shapes = vec![
        placed.rounded_box((70.0, 68.0), (100.0, 98.0), 20.0, palette.shell),
        placed
            .fill(palette.amber)
            .move_to((90.0, 68.0))
            .line_to((150.0, 68.0))
            .arc_to(20.0, false, true, (170.0, 88.0))
            .line_to((170.0, 96.0))
            .line_to((70.0, 96.0))
            .line_to((70.0, 88.0))
            .arc_to(20.0, false, true, (90.0, 68.0))
            .close()
            .shape(),
        placed.rounded_outline((70.0, 68.0), (100.0, 98.0), 20.0, 8.0, palette.outline),
        placed.rounded_box((82.0, 106.0), (76.0, 48.0), 9.0, palette.screen),
        placed.rounded_outline((82.0, 106.0), (76.0, 48.0), 9.0, 4.0, palette.outline),
    ];
    shapes.extend(placed.round_polyline(
        &[(94.0, 117.0), (108.0, 130.0), (94.0, 143.0)],
        9.0,
        palette.amber,
    ));
    shapes.push(placed.rounded_box((114.0, 136.0), (28.0, 9.0), 4.5, palette.amber));
    shapes
}

fn small_body(placed: &Placed<'_>, palette: &Palette) -> Vec<Shape> {
    let mut shapes = vec![
        placed.rounded_box((8.2, 4.2), (11.6, 12.6), 2.6, palette.shell),
        placed
            .fill(palette.amber)
            .move_to((10.8, 4.2))
            .line_to((17.2, 4.2))
            .arc_to(2.6, false, true, (19.8, 6.8))
            .line_to((19.8, 7.8))
            .line_to((8.2, 7.8))
            .line_to((8.2, 6.8))
            .arc_to(2.6, false, true, (10.8, 4.2))
            .close()
            .shape(),
        placed.rounded_outline((8.2, 4.2), (11.6, 12.6), 2.6, 1.6, palette.outline),
        placed.rounded_box((9.9, 9.2), (8.2, 5.9), 1.0, palette.screen),
    ];
    shapes.extend(placed.round_polyline(
        &[(11.6, 10.4), (13.6, 12.15), (11.6, 13.9)],
        1.3,
        palette.amber,
    ));
    shapes
}

/// The eyes: both whites in one layer so they blink together, then the pupils
/// inside them, which the full crab moves around.
fn eyes(geometry: &CrabGeometry, size: CrabSize, pose: &Pose, palette: &Palette) -> Vec<Shape> {
    let (pivot, radius, outline) = match size {
        CrabSize::Small => (SMALL_EYES, 2.5, 1.2),
        CrabSize::Full => (EYES, 15.0, 6.0),
    };
    let blink = Affine::scale_y(pivot, pose.blink);
    let placed = geometry.part(Side::Left, blink);
    let mut shapes = Vec::new();
    for at in eye_centres(size) {
        shapes.push(placed.disc(at, radius, palette.white));
        shapes.push(placed.ring(at, radius, outline, palette.outline));
    }
    let gaze = (
        pose.gaze.0 * geometry.width(),
        pose.gaze.1 * geometry.height(),
    );
    let pupils = geometry.part(Side::Left, Affine::translate(gaze.0, gaze.1).then(blink));
    for (at, highlight) in pupil_centres(size) {
        shapes.push(pupils.disc(at, pupil_radius(size), palette.outline));
        if let Some(highlight) = highlight {
            shapes.push(pupils.disc(highlight, 2.0, palette.white));
        }
    }
    shapes
}

/// The two eye centres of a drawing.
fn eye_centres(size: CrabSize) -> [(f32, f32); 2] {
    match size {
        CrabSize::Small => [(11.4, 3.4), (16.6, 3.4)],
        CrabSize::Full => [(100.0, 56.0), (140.0, 56.0)],
    }
}

/// A pupil's centre and, in the full drawing, the glint on it.
type Pupil = ((f32, f32), Option<(f32, f32)>);

/// The two pupils of a drawing.
fn pupil_centres(size: CrabSize) -> [Pupil; 2] {
    match size {
        CrabSize::Small => [
            ((11.816_667, 3.757_143), None),
            ((17.016_666, 3.757_143), None),
        ],
        CrabSize::Full => [
            ((102.5, 58.142_857), Some((104.545_45, 55.0))),
            ((142.5, 58.142_857), Some((144.545_45, 55.0))),
        ],
    }
}

/// The pupil radius of a drawing.
fn pupil_radius(size: CrabSize) -> f32 {
    match size {
        CrabSize::Small => 1.45,
        CrabSize::Full => 6.5,
    }
}
