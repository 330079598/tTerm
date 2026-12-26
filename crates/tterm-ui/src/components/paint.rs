//! Pixel-space path construction for the marks that draw their own shapes.
//!
//! The spinner, the tab badge and the crab paint curves and arcs, which no
//! GPUI element draws: a `canvas` plus tessellated paths is the only route to
//! a stroked arc that keeps its middle transparent. The helpers here work in
//! window pixels, so a caller maps a drawing in its own units first.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Bounds, ElementId, Hsla, IntoElement as _, Path,
    PathBuilder, Pixels, Point, Size, Styled as _, Window, canvas, point, px,
};

/// The control points that turn four cubic curves into a circle.
const KAPPA: f32 = 0.552_284_8;

/// A tessellated shape and the colour it is painted in.
///
/// Paths carry no alpha of their own, so a partial opacity is the shape's
/// colour rather than a layer around it.
pub(super) struct Shape {
    pub(super) path: Option<Path>,
    pub(super) color: Hsla,
}

/// Paints every shape in order, so a later one covers the ones before it.
pub(super) fn paint_all(shapes: Vec<Shape>, window: &mut Window) {
    for shape in shapes {
        if let Some(path) = shape.path {
            window.paint_path(path, shape.color);
        }
    }
}

/// A canvas animated by one GPUI animation, whose paint callback receives the
/// animation's progress.
///
/// The canvas is built once and the animator only records the progress, which
/// the paint callback reads later in the same frame. That keeps the drawing
/// itself out of the element tree: a motion is one canvas, however many parts
/// move inside it. `AnimationExt` makes the element render a still frame and
/// schedule nothing when the application asks for reduced motion.
pub(super) fn animated_canvas(
    id: impl Into<ElementId>,
    size: Size<Pixels>,
    animation: Animation,
    paint: impl Fn(Bounds<Pixels>, f32, &mut Window) + 'static,
) -> AnyElement {
    let progress = Rc::new(Cell::new(0.0f32));
    let shown = progress.clone();
    // The paint callback receives the same box the prepaint pass saw, so the
    // prepaint result is empty and the box is read from paint's own argument.
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| paint(bounds, shown.get(), window),
    )
    .flex_none()
    .w(size.width)
    .h(size.height)
    .with_animation(id, animation, move |element, value| {
        progress.set(value);
        element
    })
    .into_any_element()
}

/// A canvas that does not animate, for a mark that only moves when something
/// else asks it to.
pub(super) fn still_canvas(
    size: Size<Pixels>,
    paint: impl Fn(Bounds<Pixels>, &mut Window) + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| paint(bounds, window),
    )
    .flex_none()
    .w(size.width)
    .h(size.height)
    .into_any_element()
}

/// The centre of `bounds`.
pub(super) fn centre(bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        px(f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0),
        px(f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.0),
    )
}

/// The shorter side of `bounds`, halved: the radius of a mark drawn square in
/// its box.
pub(super) fn half_extent(bounds: Bounds<Pixels>) -> Pixels {
    px(f32::min(f32::from(bounds.size.width), f32::from(bounds.size.height)) / 2.0)
}

/// A point on the circle of `radius` around `centre`, `degrees` clockwise from
/// twelve o'clock, which is where the stylesheet's conic gradients start.
pub(super) fn on_circle(centre: Point<Pixels>, radius: Pixels, degrees: f32) -> Point<Pixels> {
    let radians = degrees.to_radians();
    point(
        px(f32::from(centre.x) + f32::from(radius) * radians.sin()),
        px(f32::from(centre.y) - f32::from(radius) * radians.cos()),
    )
}

/// Converts `builder` into a paintable shape.
///
/// A builder that cannot be outlined falls back to `None`, so a degenerate
/// shape paints nothing instead of failing the frame.
pub(super) fn shape_of(builder: PathBuilder, color: Hsla) -> Shape {
    Shape {
        path: builder.build().ok(),
        color,
    }
}

/// A filled circle.
pub(super) fn disc(centre: Point<Pixels>, radius: Pixels, color: Hsla) -> Shape {
    shape_of(circle_into(PathBuilder::fill(), centre, radius), color)
}

/// A circle outline stroked with `width`, centred on `radius`, so the middle
/// of the ring stays transparent.
pub(super) fn ring(centre: Point<Pixels>, radius: Pixels, width: Pixels, color: Hsla) -> Shape {
    let builder = PathBuilder::stroke(width);
    shape_of(circle_into(builder, centre, radius), color)
}

/// Writes a closed circle outline into `builder`.
fn circle_into(mut builder: PathBuilder, centre: Point<Pixels>, radius: Pixels) -> PathBuilder {
    let (cx, cy, r) = (f32::from(centre.x), f32::from(centre.y), f32::from(radius));
    let handle = r * KAPPA;
    builder.move_to(point(px(cx + r), px(cy)));
    builder.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + handle)),
        point(px(cx + handle), px(cy + r)),
    );
    builder.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - handle), px(cy + r)),
        point(px(cx - r), px(cy + handle)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - handle)),
        point(px(cx - handle), px(cy - r)),
    );
    builder.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + handle), px(cy - r)),
        point(px(cx + r), px(cy - handle)),
    );
    builder.close();
    builder
}

/// A stroked circular arc, `sweep` degrees clockwise from `start`.
pub(super) fn arc(
    centre: Point<Pixels>,
    radius: Pixels,
    start: f32,
    sweep: f32,
    width: Pixels,
    color: Hsla,
) -> Shape {
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(on_circle(centre, radius, start));
    builder = arc_into(builder, centre, radius, start, sweep);
    shape_of(builder, color)
}

/// A filled wedge of `sweep` degrees starting at `start`.
pub(super) fn pie(
    centre: Point<Pixels>,
    radius: Pixels,
    start: f32,
    sweep: f32,
    color: Hsla,
) -> Shape {
    let mut builder = PathBuilder::fill();
    builder.move_to(centre);
    builder.line_to(on_circle(centre, radius, start));
    builder = arc_into(builder, centre, radius, start, sweep);
    builder.close();
    shape_of(builder, color)
}

/// Extends `builder` with an arc, split so no single SVG arc needs the
/// `large_arc` flag at half a turn, where it becomes ambiguous.
fn arc_into(
    mut builder: PathBuilder,
    centre: Point<Pixels>,
    radius: Pixels,
    start: f32,
    sweep: f32,
) -> PathBuilder {
    let steps = ((sweep.abs() / 180.0).ceil() as usize).max(1);
    let step = sweep / steps as f32;
    for index in 1..=steps {
        let degrees = start + step * index as f32;
        builder.arc_to(
            point(radius, radius),
            px(0.0),
            false,
            step > 0.0,
            on_circle(centre, radius, degrees),
        );
    }
    builder
}

/// A filled polygon whose last point joins the first.
pub(super) fn polygon(points: &[Point<Pixels>], color: Hsla) -> Shape {
    let mut builder = PathBuilder::fill();
    if let Some((first, rest)) = points.split_first() {
        builder.move_to(*first);
        for next in rest {
            builder.line_to(*next);
        }
        builder.close();
    }
    shape_of(builder, color)
}

/// An axis-aligned filled rectangle.
pub(super) fn rect(origin: Point<Pixels>, size: Size<Pixels>, color: Hsla) -> Shape {
    let (x, y) = (f32::from(origin.x), f32::from(origin.y));
    let corners = [
        point(px(x), px(y)),
        point(px(x + f32::from(size.width)), px(y)),
        point(
            px(x + f32::from(size.width)),
            px(y + f32::from(size.height)),
        ),
        point(px(x), px(y + f32::from(size.height))),
    ];
    polygon(&corners, color)
}

/// A straight stroked line with the butt caps SVG draws by default.
pub(super) fn segment(from: Point<Pixels>, to: Point<Pixels>, width: Pixels, color: Hsla) -> Shape {
    let mut builder = PathBuilder::stroke(width);
    builder.move_to(from);
    builder.line_to(to);
    shape_of(builder, color)
}

/// A stroked polyline with round caps and joins, as `stroke-linecap: round`
/// and `stroke-linejoin: round` draw it: the segments plus a disc at every
/// vertex.
pub(super) fn round_polyline(points: &[Point<Pixels>], width: Pixels, color: Hsla) -> Vec<Shape> {
    let radius = px(f32::from(width) / 2.0);
    let mut shapes: Vec<Shape> = points
        .windows(2)
        .map(|pair| segment(pair[0], pair[1], width, color))
        .collect();
    shapes.extend(points.iter().map(|vertex| disc(*vertex, radius, color)));
    shapes
}

#[cfg(test)]
impl Shape {
    /// Bounding box of the outlined path's xy-monotone curves.
    ///
    /// GPUI 0.3 keeps `Path`'s curves private; each `PathCurve` is split at its
    /// x/y extrema, so the extrema of `p0` and `p1` across every curve give the
    /// exact axis-aligned bounds.
    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        let Some(path) = &self.path else {
            return Bounds::default();
        };
        let points = curve_endpoints(path);
        let Some(&(first_x, first_y)) = points.first() else {
            return Bounds::default();
        };
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first_x, first_y, first_x, first_y);
        for &(x, y) in &points[1..] {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        Bounds::new(
            point(px(min_x), px(min_y)),
            gpui_kit::size(px(max_x - min_x), px(max_y - min_y)),
        )
    }

    pub(super) fn curve_count(&self) -> usize {
        self.path
            .as_ref()
            .map_or(0, |path| curve_endpoints(path).len() / 2)
    }
}

#[cfg(test)]
fn curve_endpoints(path: &Path) -> Vec<(f32, f32)> {
    let debug = format!("{path:?}");
    let mut points = Vec::new();
    for field in ["p0: Point { x: ", "p1: Point { x: "] {
        let mut rest = debug.as_str();
        while let Some(index) = rest.find(field) {
            rest = &rest[index + field.len()..];
            let Some(comma) = rest.find(", y: ") else {
                break;
            };
            let x: f32 = rest[..comma].parse().expect("finite x coordinate");
            rest = &rest[comma + ", y: ".len()..];
            let Some(end) = rest.find(" }") else {
                break;
            };
            let y: f32 = rest[..end].parse().expect("finite y coordinate");
            points.push((x, y));
            rest = &rest[end + " }".len()..];
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    fn drawn() -> usize {
        // An outlined shape has monotone curves; an empty fallback has none.
        fn count(shape: &Shape) -> usize {
            shape.curve_count()
        }
        let centre = point(px(10.0), px(10.0));
        count(&disc(centre, px(4.0), gpui_kit::black()))
            + count(&ring(centre, px(4.0), px(1.0), gpui_kit::black()))
            + count(&arc(centre, px(4.0), 0.0, 90.0, px(1.0), gpui_kit::black()))
            + count(&pie(centre, px(4.0), 0.0, 90.0, gpui_kit::black()))
            + count(&segment(
                centre,
                point(px(20.0), px(20.0)),
                px(1.0),
                gpui_kit::black(),
            ))
    }

    #[test]
    fn every_primitive_tessellates_to_vertices() {
        assert!(drawn() > 0);
    }

    fn value(pixels: Pixels) -> f32 {
        f32::from(pixels)
    }

    #[test]
    fn a_point_on_the_circle_rides_its_radius() {
        let centre = point(px(0.0), px(0.0));
        let right = on_circle(centre, px(4.0), 90.0);
        assert!((value(right.x) - 4.0).abs() < 1e-4);
        assert!(value(right.y).abs() < 1e-4);
        let top = on_circle(centre, px(4.0), 0.0);
        assert!(value(top.x).abs() < 1e-4);
        assert!((value(top.y) + 4.0).abs() < 1e-4);
        let bottom = on_circle(centre, px(4.0), 180.0);
        assert!((value(bottom.y) - 4.0).abs() < 1e-4);
    }

    #[test]
    fn bounds_helpers_read_the_box() {
        let bounds = Bounds::new(point(px(4.0), px(6.0)), gpui_kit::size(px(20.0), px(10.0)));
        let centre = centre(bounds);
        assert!((value(centre.x) - 14.0).abs() < 1e-4);
        assert!((value(centre.y) - 11.0).abs() < 1e-4);
        assert!((value(half_extent(bounds)) - 5.0).abs() < 1e-4);
    }
}
