//! The logo crab's parts, drawn from the small logo in `scripts/app-icon/art.mjs`.
//!
//! The drawing keeps the logo's 1024-unit coordinates. Every part is a polygon
//! mapped through the pose of the frame: the arms swing from the shoulder, the
//! outer jaws hinge at the middle of the claw, the eye stalks sway from their
//! base and the eyes blink down onto them. The right half mirrors the left.
//! Holes are extra contours of the same path, which GPUI fills even-odd, so
//! the prompt and pupils show whatever is behind the crab.

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Point, point, px};

use super::motion::Pose;
use crate::components::crab::geometry::Affine;
use crate::components::paint::{Shape, shape_of};

/// A point in the logo's 1024-unit drawing.
type Pt = (f32, f32);

/// The box the drawing fills: its left and top edges, and its size. It leaves
/// room above the eyes and below the body for the hop and the dip.
const LEFT: f32 = 96.0;
const TOP: f32 = 224.0;
const WIDTH: f32 = 832.0;
const HEIGHT: f32 = 552.0;
/// The width of the drawing over its height.
pub(super) const RATIO: f32 = WIDTH / HEIGHT;
/// The vertical line the right half mirrors across.
const MIDLINE: f32 = 512.0;

/// The left eye stalk: its base, its top and half its width.
const STALK_BASE: Pt = (440.0, 440.0);
const STALK_TOP: Pt = (440.0, 360.0);
const STALK_HALF: f32 = 24.0;
/// The left eye, which blinks down onto the top of its stalk.
const EYE: Pt = (440.0, 300.0);
const EYE_RADIUS: f32 = 60.0;
const EYE_PIVOT: Pt = (440.0, 360.0);
/// The left pupil, a little right of the middle; the right pupil is placed so
/// both look the same way.
const PUPIL_OFFSET: Pt = (10.0, 4.0);
const PUPIL_RADIUS: f32 = 22.0;
/// The left arm: from the shoulder inside the body to the claw.
const SHOULDER: Pt = (360.0, 600.0);
const ARM_HALF: f32 = 35.0;
/// The left claw: its middle, radius, the way its mouth points and half the
/// mouth's opening, in degrees clockwise from three o'clock.
const CLAW: Pt = (236.0, 446.0);
const CLAW_RADIUS: f32 = 104.0;
const CLAW_MOUTH: f32 = -105.0;
const CLAW_OPENING: f32 = 36.0;
/// The body, a rounded terminal window.
const BODY_MIN: Pt = (318.0, 420.0);
const BODY_SIZE: Pt = (388.0, 340.0);
const BODY_RADIUS: f32 = 100.0;
/// The prompt cut out of the body: the chevron, the cursor and half the width
/// of their strokes.
const CHEVRON: [Pt; 3] = [(410.0, 530.0), (482.0, 590.0), (410.0, 650.0)];
const CURSOR: [Pt; 2] = [(524.0, 650.0), (624.0, 650.0)];
const PROMPT_HALF: f32 = 32.0;
/// How many degrees one straight segment of an arc spans.
const ARC_STEP: f32 = 10.0;

/// Which half of the drawing a part belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

impl Side {
    const BOTH: [Self; 2] = [Self::Left, Self::Right];

    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

/// One filled part of the crab: its contours, in which a contour inside
/// another is a hole.
pub(super) type Part = Vec<Vec<Pt>>;

/// Where the drawing lands in the window.
struct Frame {
    /// The window position of the drawing box's centre.
    centre: (f32, f32),
    scale: f32,
}

impl Frame {
    /// The drawing fitted inside `bounds` and centred in it, because the box
    /// width is rounded to whole pixels and so never has the exact ratio.
    fn new(bounds: Bounds<Pixels>) -> Self {
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        Self {
            centre: (
                f32::from(bounds.origin.x) + width / 2.0,
                f32::from(bounds.origin.y) + height / 2.0,
            ),
            scale: (width / WIDTH).min(height / HEIGHT),
        }
    }

    /// A drawing point in window pixels.
    fn point(&self, at: Pt) -> Point<Pixels> {
        point(
            px(self.centre.0 + (at.0 - LEFT - WIDTH / 2.0) * self.scale),
            px(self.centre.1 + (at.1 - TOP - HEIGHT / 2.0) * self.scale),
        )
    }

    /// One filled path of `contours`, in which a contour inside another is a
    /// hole.
    fn fill(&self, contours: &[Vec<Pt>], color: Hsla) -> Shape {
        let mut builder = PathBuilder::fill();
        for contour in contours {
            if let Some((first, rest)) = contour.split_first() {
                builder.move_to(self.point(*first));
                for at in rest {
                    builder.line_to(self.point(*at));
                }
                builder.close();
            }
        }
        shape_of(builder, color)
    }
}

/// Every shape of the crab in `pose`, in paint order, filling `bounds`.
pub(super) fn shapes(bounds: Bounds<Pixels>, pose: &Pose, pupils: bool, color: Hsla) -> Vec<Shape> {
    let frame = Frame::new(bounds);
    parts(pose, pupils)
        .iter()
        .map(|part| frame.fill(part, color))
        .collect()
}

/// Every part of the crab in `pose`, in paint order, in drawing units with the
/// whole figure's bob applied.
pub(super) fn parts(pose: &Pose, pupils: bool) -> Vec<Part> {
    let mut parts = Vec::new();
    for side in Side::BOTH {
        parts.extend(eye(pose, side, pupils));
    }
    for side in Side::BOTH {
        parts.extend(arm(pose, side));
    }
    parts.push(body(pose.cursor));
    for contour in parts.iter_mut().flatten() {
        for at in contour {
            at.1 += pose.bob;
        }
    }
    parts
}

/// A drawing point in units of the drawing box's height, measured from its
/// top-left corner, so x runs from 0 to [`RATIO`] and y from 0 to 1.
pub(super) fn normalized(at: Pt) -> [f32; 2] {
    [(at.0 - LEFT) / HEIGHT, (at.1 - TOP) / HEIGHT]
}

/// One eye stalk and the eye on it, with its pupil cut out when `pupils`.
fn eye(pose: &Pose, side: Side, pupils: bool) -> [Part; 2] {
    let sway = Affine::rotate(STALK_BASE, pose.sway[side.index()]);
    let blink = Affine::scale_y(EYE_PIVOT, pose.blink).then(sway);
    let stalk = placed(capsule(STALK_BASE, STALK_TOP, STALK_HALF), sway, side);
    let mut eye = vec![placed(circle(EYE, EYE_RADIUS), blink, side)];
    if pupils {
        // Mirroring flips the pupil's offset, so the right one is placed on
        // the other side first and both end up looking the same way.
        let dx = match side {
            Side::Left => PUPIL_OFFSET.0,
            Side::Right => -PUPIL_OFFSET.0,
        };
        let pupil = (EYE.0 + dx, EYE.1 + PUPIL_OFFSET.1);
        eye.push(placed(circle(pupil, PUPIL_RADIUS), blink, side));
    }
    [vec![stalk], eye]
}

/// One arm and the two jaws of its claw.
///
/// The outer jaw overlaps the inner one at the back of the claw, so no gap
/// opens there while it swings shut.
fn arm(pose: &Pose, side: Side) -> [Part; 3] {
    let index = side.index();
    let swing = Affine::rotate(SHOULDER, pose.arm[index]);
    let hinge = Affine::rotate(CLAW, pose.jaw[index]).then(swing);
    let limb = placed(capsule(SHOULDER, CLAW, ARM_HALF), swing, side);
    let inner = sector(
        CLAW,
        CLAW_RADIUS,
        CLAW_MOUTH + CLAW_OPENING,
        CLAW_MOUTH + 250.0,
    );
    let outer = sector(
        CLAW,
        CLAW_RADIUS,
        CLAW_MOUTH + 110.0,
        CLAW_MOUTH + 360.0 - CLAW_OPENING,
    );
    [
        vec![limb],
        vec![placed(inner, swing, side)],
        vec![placed(outer, hinge, side)],
    ]
}

/// The body with the prompt cut out of it, the cursor only while it is lit.
fn body(cursor: bool) -> Part {
    let mut contours = vec![
        rounded_rect(BODY_MIN, BODY_SIZE, BODY_RADIUS),
        chevron_outline(CHEVRON, PROMPT_HALF),
    ];
    if cursor {
        contours.push(capsule(CURSOR[0], CURSOR[1], PROMPT_HALF));
    }
    contours
}

/// `points` through `transform`, and mirrored when they belong to the right.
fn placed(points: Vec<Pt>, transform: Affine, side: Side) -> Vec<Pt> {
    points
        .into_iter()
        .map(|at| {
            let (x, y) = transform.apply(at);
            match side {
                Side::Left => (x, y),
                Side::Right => (2.0 * MIDLINE - x, y),
            }
        })
        .collect()
}

/// The point at `degrees` clockwise from three o'clock on a circle.
fn on_circle(centre: Pt, radius: f32, degrees: f32) -> Pt {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (centre.0 + radius * cos, centre.1 + radius * sin)
}

/// The points of an arc from `from` through `sweep` degrees, both ends
/// included.
fn arc(centre: Pt, radius: f32, from: f32, sweep: f32) -> Vec<Pt> {
    let steps = ((sweep.abs() / ARC_STEP).ceil() as usize).max(1);
    (0..=steps)
        .map(|step| on_circle(centre, radius, from + sweep * step as f32 / steps as f32))
        .collect()
}

fn circle(centre: Pt, radius: f32) -> Vec<Pt> {
    let mut points = arc(centre, radius, 0.0, 360.0);
    points.pop();
    points
}

/// A pie slice from `from` to `to` degrees, clockwise.
fn sector(centre: Pt, radius: f32, from: f32, to: f32) -> Vec<Pt> {
    let mut points = vec![centre];
    points.extend(arc(centre, radius, from, to - from));
    points
}

/// A straight stroke from `from` to `to` with round caps, as one outline.
fn capsule(from: Pt, to: Pt, half: f32) -> Vec<Pt> {
    let heading = (to.1 - from.1).atan2(to.0 - from.0).to_degrees();
    let mut points = arc(to, half, heading - 90.0, 180.0);
    points.extend(arc(from, half, heading + 90.0, 180.0));
    points
}

fn rounded_rect(min: Pt, size: Pt, radius: f32) -> Vec<Pt> {
    let (x, y) = min;
    let (width, height) = size;
    let r = radius.clamp(0.0, width.min(height) / 2.0);
    let corners = [
        ((x + width - r, y + r), -90.0),
        ((x + width - r, y + height - r), 0.0),
        ((x + r, y + height - r), 90.0),
        ((x + r, y + r), 180.0),
    ];
    corners
        .into_iter()
        .flat_map(|(centre, from)| arc(centre, r, from, 90.0))
        .collect()
}

/// The outline of a two-segment stroke with round caps, a round outer join and
/// a mitred inner one, as one contour so it cuts a single hole.
///
/// The stroke must turn clockwise at its middle point, as the prompt's `>`
/// does: its outer side is then the left of the direction of travel.
fn chevron_outline(points: [Pt; 3], half: f32) -> Vec<Pt> {
    let [start, turn, end] = points;
    let heading = |from: Pt, to: Pt| (to.1 - from.1).atan2(to.0 - from.0).to_degrees();
    let first = heading(start, turn);
    let second = heading(turn, end);
    let mut outline = arc(turn, half, first - 90.0, second - first);
    outline.extend(arc(end, half, second - 90.0, 180.0));
    outline.push(inner_join(start, turn, end, half));
    outline.extend(arc(start, half, first + 90.0, 180.0));
    outline
}

/// Where the two offset edges on the inside of a clockwise turn meet.
fn inner_join(start: Pt, turn: Pt, end: Pt, half: f32) -> Pt {
    let unit = |from: Pt, to: Pt| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let length = dx.hypot(dy).max(f32::EPSILON);
        (dx / length, dy / length)
    };
    let (d1, d2) = (unit(start, turn), unit(turn, end));
    // The inside of a clockwise turn is the right of the direction of travel.
    let right = |d: Pt| (-d.1, d.0);
    let (n1, n2) = (right(d1), right(d2));
    let p1 = (start.0 + n1.0 * half, start.1 + n1.1 * half);
    let p2 = (turn.0 + n2.0 * half, turn.1 + n2.1 * half);
    let cross = d1.0 * d2.1 - d1.1 * d2.0;
    if cross.abs() < f32::EPSILON {
        return (turn.0 + n1.0 * half, turn.1 + n1.1 * half);
    }
    let t = ((p2.0 - p1.0) * d2.1 - (p2.1 - p1.1) * d2.0) / cross;
    (p1.0 + d1.0 * t, p1.1 + d1.1 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extent(points: &[Pt]) -> (f32, f32, f32, f32) {
        points.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(left, top, right, bottom), &(x, y)| {
                (left.min(x), top.min(y), right.max(x), bottom.max(y))
            },
        )
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.5
    }

    #[test]
    fn a_capsule_reaches_half_its_width_past_both_ends() {
        let (left, top, right, bottom) = extent(&capsule((0.0, 0.0), (100.0, 0.0), 10.0));
        assert!(close(left, -10.0) && close(right, 110.0), "{left}..{right}");
        assert!(close(top, -10.0) && close(bottom, 10.0), "{top}..{bottom}");
    }

    #[test]
    fn a_rounded_rect_fills_its_box() {
        let (left, top, right, bottom) = extent(&rounded_rect((10.0, 20.0), (100.0, 50.0), 80.0));
        assert!(close(left, 10.0) && close(right, 110.0));
        assert!(close(top, 20.0) && close(bottom, 70.0));
    }

    #[test]
    fn the_prompt_chevron_is_one_outline_around_its_stroke() {
        let outline = chevron_outline(CHEVRON, PROMPT_HALF);
        let (left, top, right, bottom) = extent(&outline);
        // The round caps reach half the stroke past the two ends, and the
        // round outer join half the stroke past the tip.
        assert!(close(left, CHEVRON[0].0 - PROMPT_HALF), "left {left}");
        assert!(close(top, CHEVRON[0].1 - PROMPT_HALF), "top {top}");
        assert!(close(bottom, CHEVRON[2].1 + PROMPT_HALF), "bottom {bottom}");
        assert!(close(right, CHEVRON[1].0 + PROMPT_HALF), "right {right}");
        // The mitred inner corner sits left of the tip, inside the `>`.
        let join = inner_join(CHEVRON[0], CHEVRON[1], CHEVRON[2], PROMPT_HALF);
        assert!(join.0 < CHEVRON[1].0 - PROMPT_HALF);
        assert!(close(join.1, CHEVRON[1].1));
    }

    #[test]
    fn the_right_half_mirrors_the_left() {
        let left = placed(vec![CLAW], Affine::IDENTITY, Side::Left);
        let right = placed(vec![CLAW], Affine::IDENTITY, Side::Right);
        assert_eq!(left[0], CLAW);
        assert!(close(right[0].0, 2.0 * MIDLINE - CLAW.0));
        assert_eq!(right[0].1, CLAW.1);
    }

    #[test]
    fn the_drawing_box_is_centred_on_the_midline() {
        assert!(close(LEFT + WIDTH / 2.0, MIDLINE));
        // The box holds the eyes and the body with room to move.
        assert!(TOP < EYE.1 - EYE_RADIUS);
        assert!(TOP + HEIGHT > BODY_MIN.1 + BODY_SIZE.1);
    }
}
