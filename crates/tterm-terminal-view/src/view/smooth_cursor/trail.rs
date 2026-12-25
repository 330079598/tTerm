//! Shape geometry and the elastic four-corner trail kinematics.
//!
//! A trail animation tracks the four corners of the cursor shape in grid-relative
//! logical pixels. Each corner has its own duration: leading corners catch up
//! quickly while trailing corners stretch the tail behind the cursor.

use std::time::Duration;

use tterm_terminal::snapshot::CursorShape;

use super::super::font::CellGeometry;
use super::super::paint::CursorPaint;
use super::{CursorRect, CursorTrailPaint, TRAIL_FAST_DURATION, TRAIL_SLOW_DURATION};

/// The four cursor corners of one in-flight trail animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TrailAnimation {
    pub(super) from_corners: [(f32, f32); 4],
    pub(super) to_corners: [(f32, f32); 4],
    pub(super) corner_durations: [Duration; 4],
    pub(super) active: bool,
}

impl TrailAnimation {
    /// Builds an animation between two sets of corner positions.
    pub(super) fn new(
        from_corners: [(f32, f32); 4],
        to_corners: [(f32, f32); 4],
        active: bool,
    ) -> Self {
        Self {
            from_corners,
            to_corners,
            corner_durations: corner_durations(from_corners, to_corners),
            active,
        }
    }

    /// Samples the four corner positions at `elapsed`.
    pub(super) fn sample(&self, elapsed: Duration) -> [(f32, f32); 4] {
        let mut sampled = [(0.0, 0.0); 4];
        for (index, corner) in sampled.iter_mut().enumerate() {
            let t = ease_out_cubic(progress(elapsed, self.corner_durations[index]));
            *corner = lerp_point(self.from_corners[index], self.to_corners[index], t);
        }
        sampled
    }

    /// Moves both ends of the animation up by `dy`, as a scroll shift does.
    pub(super) fn shift_y(&mut self, dy: f32) {
        for corner in &mut self.from_corners {
            corner.1 -= dy;
        }
        for corner in &mut self.to_corners {
            corner.1 -= dy;
        }
    }
}

/// The visual geometry of a cursor shape inside `rect`.
pub(in crate::view) fn shape_rect(rect: CursorRect, shape: CursorShape) -> CursorRect {
    match shape {
        CursorShape::Beam => CursorRect { width: 2.0, ..rect },
        CursorShape::Underline => CursorRect {
            y: rect.y + rect.height - 2.0,
            height: 2.0,
            ..rect
        },
        CursorShape::Block | CursorShape::HollowBlock | CursorShape::Hidden => rect,
    }
}

/// Cubic ease-out, so motion starts quickly and settles gently.
pub(in crate::view) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Fraction of `duration` completed by `elapsed`, clamped to one.
pub(super) fn progress(elapsed: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

fn lerp_point(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

/// The average of four corners, used as the trail's center.
pub(super) fn centroid(corners: [(f32, f32); 4]) -> (f32, f32) {
    let x = corners.iter().map(|corner| corner.0).sum::<f32>() / 4.0;
    let y = corners.iter().map(|corner| corner.1).sum::<f32>() / 4.0;
    (x, y)
}

/// The four corners of a rectangle in `[TL, TR, BR, BL]` order.
pub(super) fn corners(rect: CursorRect) -> [(f32, f32); 4] {
    let right = rect.x + rect.width;
    let bottom = rect.y + rect.height;
    [
        (rect.x, rect.y),
        (right, rect.y),
        (right, bottom),
        (rect.x, bottom),
    ]
}

/// How far apart two centers are, measured in cells.
///
/// Without valid positive cell metrics a distance cannot be measured, so this
/// reports zero and suppresses the trail instead of producing infinity.
pub(super) fn distance_in_cells(from: (f32, f32), to: (f32, f32), metrics: &CellGeometry) -> f32 {
    if !metrics.cell_width.is_finite()
        || !metrics.cell_height.is_finite()
        || metrics.cell_width <= 0.0
        || metrics.cell_height <= 0.0
    {
        return 0.0;
    }
    let dx = (to.0 - from.0) / metrics.cell_width;
    let dy = (to.1 - from.1) / metrics.cell_height;
    (dx * dx + dy * dy).sqrt()
}

/// Per-corner catch-up durations assigned from the movement direction.
///
/// Corners ahead along the direction of travel are leading corners and finish
/// at [`TRAIL_FAST_DURATION`]; corners behind stretch the tail over
/// [`TRAIL_SLOW_DURATION`].
fn corner_durations(from_corners: [(f32, f32); 4], to_corners: [(f32, f32); 4]) -> [Duration; 4] {
    let from_center = centroid(from_corners);
    let target_center = centroid(to_corners);
    let dx = target_center.0 - from_center.0;
    let dy = target_center.1 - from_center.1;
    let length = (dx * dx + dy * dy).sqrt();
    if length <= 1e-4 {
        return [TRAIL_FAST_DURATION; 4];
    }
    let direction = (dx / length, dy / length);
    let mut projections = [0.0f32; 4];
    for (index, corner) in to_corners.iter().enumerate() {
        projections[index] =
            (corner.0 - target_center.0) * direction.0 + (corner.1 - target_center.1) * direction.1;
    }
    let min_projection = projections.iter().copied().fold(f32::INFINITY, f32::min);
    let max_projection = projections
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let span = max_projection - min_projection;
    if span <= 1e-4 {
        return [TRAIL_FAST_DURATION; 4];
    }
    let fast = TRAIL_FAST_DURATION.as_secs_f32();
    let slow = TRAIL_SLOW_DURATION.as_secs_f32();
    projections.map(|projection| {
        let rank = ((max_projection - projection) / span).clamp(0.0, 1.0);
        Duration::from_secs_f32(fast + (slow - fast) * rank)
    })
}

/// Builds the optional trail polygon and its fading opacity.
pub(super) fn trail_paint(
    trail: &TrailAnimation,
    rect: CursorRect,
    cursor: &CursorPaint,
    elapsed: Duration,
    scale_factor: f32,
) -> Option<CursorTrailPaint> {
    let trail_progress = progress(elapsed, TRAIL_SLOW_DURATION);
    if !trail.active || trail_progress >= 1.0 {
        return None;
    }
    let base = if cursor.focused { 0.62 } else { 0.30 };
    let opacity = (base * (1.0 - trail_progress)).clamp(0.0, 1.0);
    if opacity < 0.01 {
        return None;
    }
    let trail_corners = trail
        .sample(elapsed)
        .map(|corner| snap_point(corner, scale_factor));
    let current_corners = corners(shape_rect(rect, cursor.shape));
    if max_corner_distance(trail_corners, current_corners) <= 1.0 {
        return None;
    }
    let mut points = Vec::with_capacity(8);
    points.extend(trail_corners);
    points.extend(current_corners);
    let polygon = convex_hull(points);
    if polygon.len() < 3 {
        return None;
    }
    Some(CursorTrailPaint { polygon, opacity })
}

fn max_corner_distance(a: [(f32, f32); 4], b: [(f32, f32); 4]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&p, &q)| point_distance(p, q))
        .fold(0.0, f32::max)
}

fn point_distance(p: (f32, f32), q: (f32, f32)) -> f32 {
    let dx = p.0 - q.0;
    let dy = p.1 - q.1;
    (dx * dx + dy * dy).sqrt()
}

fn snap_scale(scale_factor: f32) -> f32 {
    if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    }
}

fn snap_value(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

fn snap_point(point: (f32, f32), scale_factor: f32) -> (f32, f32) {
    let scale = snap_scale(scale_factor);
    (snap_value(point.0, scale), snap_value(point.1, scale))
}

/// Snaps a cursor rectangle to physical device pixels.
pub(super) fn snap_rect(rect: CursorRect, scale_factor: f32) -> CursorRect {
    let scale = snap_scale(scale_factor);
    CursorRect {
        x: snap_value(rect.x, scale),
        y: snap_value(rect.y, scale),
        width: snap_value(rect.width, scale),
        height: snap_value(rect.height, scale),
    }
}

/// A 2D monotone chain convex hull, returning counter-clockwise vertices.
pub(in crate::view) fn convex_hull(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    if points.len() < 3 {
        return points;
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup_by(|a, b| (a.0 - b.0).abs() <= f32::EPSILON && (a.1 - b.1).abs() <= f32::EPSILON);
    if points.len() < 3 {
        return points;
    }
    let cross = |o: (f32, f32), p: (f32, f32), q: (f32, f32)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let mut lower: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for point in points.iter().copied() {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], point) <= 0.0
        {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for point in points.iter().rev().copied() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], point) <= 0.0
        {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}
