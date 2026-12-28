//! Drawing units and placed paths for the crab.
//!
//! `src/assets/crab/*.svg` are stacked at one size, so every part shares its
//! viewBox and only the transform origins differ. The full drawing uses
//! `0 24 240 176`; the small one `0 0 28 18`. A part is drawn in those units
//! and mapped through an [`Affine`] here, which keeps the shapes readable next
//! to the SVG source they come from.

use gpui_kit::{Bounds, Hsla, PathBuilder, Pixels, Point, point, px};

use crate::components::paint::{self, Shape};

/// The two drawings: the full one from 32 px up, the small one below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CrabSize {
    /// `small-*.svg`, at 28 by 18 units.
    Small,
    /// The full drawing, at 240 by 176 units starting at y = 24.
    Full,
}

impl CrabSize {
    /// The drawing used at `height` points.
    pub(super) fn for_height(height: f32) -> Self {
        if height < super::SMALL_BELOW {
            Self::Small
        } else {
            Self::Full
        }
    }

    /// The drawing's width over its height.
    pub(super) fn ratio(self) -> f32 {
        match self {
            Self::Small => 28.0 / 18.0,
            Self::Full => 240.0 / 176.0,
        }
    }

    /// The width the crab takes at `height` points.
    pub(super) fn width(self, height: f32) -> f32 {
        (height * self.ratio()).round()
    }

    /// The viewBox: its width, its height and its top edge.
    pub(super) fn view_box(self) -> (f32, f32, f32) {
        match self {
            Self::Small => (28.0, 18.0, 0.0),
            Self::Full => (240.0, 176.0, 24.0),
        }
    }

    /// The width of the viewBox, which a mirrored part reflects across.
    pub(super) fn mirror(self) -> f32 {
        self.view_box().0
    }
}

/// Which half of the drawing a part belongs to.
///
/// CSS mirrors the right claw with `scaleX(-1)`, so a part is drawn once on
/// the left and reflected here rather than authored twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}

impl Side {
    /// Both sides, left first, in the order the drawing stacks them.
    pub(super) const BOTH: [Self; 2] = [Self::Left, Self::Right];

    /// The index of this side in [`Side::BOTH`], for looking up its pose.
    pub(super) fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

/// A 2D affine transform in drawing units, which the logo crab draws with too.
///
/// `x' = a x + c y + e` and `y' = b x + d y + f`, the same layout as the
/// stylesheet's `matrix()`, so a rotation reads the way CSS writes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Affine {
    pub(super) a: f32,
    pub(super) b: f32,
    pub(super) c: f32,
    pub(super) d: f32,
    pub(super) e: f32,
    pub(super) f: f32,
}

impl Affine {
    /// Leaving a point where it is.
    pub(crate) const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// Turning a part about `pivot` by `degrees` (`rotate(deg)`).
    ///
    /// The drawing's y axis points down, so a positive angle turns clockwise,
    /// which is what a positive CSS `rotate()` does too.
    pub(crate) fn rotate(pivot: (f32, f32), degrees: f32) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (x, y) = pivot;
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: x - cos * x + sin * y,
            f: y - sin * x - cos * y,
        }
    }

    /// Squashing a part vertically about `pivot` (`scaleY(k)`).
    pub(crate) fn scale_y(pivot: (f32, f32), factor: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: factor,
            e: 0.0,
            f: pivot.1 - factor * pivot.1,
        }
    }

    /// Moving a part by `x` and `y` (`translate(x, y)`).
    pub(super) fn translate(x: f32, y: f32) -> Self {
        Self {
            e: x,
            f: y,
            ..Self::IDENTITY
        }
    }

    /// The transform that applies `self` first and `outer` after it, the way a
    /// child's transform composes with its parent's.
    pub(crate) fn then(self, outer: Self) -> Self {
        Self {
            a: outer.a * self.a + outer.c * self.b,
            b: outer.b * self.a + outer.d * self.b,
            c: outer.a * self.c + outer.c * self.d,
            d: outer.b * self.c + outer.d * self.d,
            e: outer.a * self.e + outer.c * self.f + outer.e,
            f: outer.b * self.e + outer.d * self.f + outer.f,
        }
    }

    /// Where the transform takes `point`.
    pub(crate) fn apply(self, point: (f32, f32)) -> (f32, f32) {
        (
            self.a * point.0 + self.c * point.1 + self.e,
            self.b * point.0 + self.d * point.1 + self.f,
        )
    }
}

/// The element box a drawing fills, and the bob the whole figure rides.
#[derive(Clone, Copy, Debug)]
pub(super) struct CrabGeometry {
    size: CrabSize,
    origin: Point<Pixels>,
    width: f32,
    height: f32,
    scale: f32,
    bob: Pixels,
}

impl CrabGeometry {
    /// The geometry of a drawing of `size` filling `bounds`.
    pub(super) fn new(size: CrabSize, bounds: Bounds<Pixels>) -> Self {
        let (_, view_height, _) = size.view_box();
        let height = f32::from(bounds.size.height);
        Self {
            size,
            origin: bounds.origin,
            width: f32::from(bounds.size.width),
            height,
            scale: if view_height > 0.0 {
                height / view_height
            } else {
                0.0
            },
            bob: px(0.0),
        }
    }

    pub(super) fn size(&self) -> CrabSize {
        self.size
    }

    /// The same geometry with the whole figure shifted down by `fraction` of
    /// its height, as the pinch bob and the knock thud move it.
    pub(super) fn with_bob(mut self, fraction: f32) -> Self {
        self.bob = px(fraction * self.height);
        self
    }

    /// The drawing's width in points, which a horizontal fraction multiplies.
    pub(super) fn width(&self) -> f32 {
        self.width
    }

    /// The drawing's height in points, which a vertical fraction multiplies.
    pub(super) fn height(&self) -> f32 {
        self.height
    }

    /// One part of the drawing: its side and its transform.
    pub(super) fn part(&self, side: Side, transform: Affine) -> Placed<'_> {
        Placed {
            geometry: self,
            side,
            transform,
        }
    }

    /// A drawing point mapped to the window, through `transform` and then the
    /// mirror of the right side.
    fn map(&self, at: (f32, f32), side: Side, transform: Affine) -> Point<Pixels> {
        let (x, y) = transform.apply(at);
        let (_, _, top) = self.size.view_box();
        let x = match side {
            Side::Left => x,
            Side::Right => self.size.mirror() - x,
        };
        point(
            px(f32::from(self.origin.x) + x * self.scale),
            px(f32::from(self.origin.y) + (y - top) * self.scale + f32::from(self.bob)),
        )
    }

    /// A length in drawing units as window points.
    fn length(&self, units: f32) -> Pixels {
        px(units * self.scale)
    }
}

/// A part of the drawing, ready to be turned into paths.
#[derive(Clone, Copy)]
pub(super) struct Placed<'a> {
    geometry: &'a CrabGeometry,
    side: Side,
    transform: Affine,
}

impl Placed<'_> {
    /// Maps a drawing point to the window.
    pub(super) fn point(&self, point: (f32, f32)) -> Point<Pixels> {
        self.geometry.map(point, self.side, self.transform)
    }

    /// A filled path in drawing units.
    pub(super) fn fill(&self, color: Hsla) -> Contour<'_> {
        Contour {
            placed: *self,
            path: PathBuilder::fill(),
            color,
        }
    }

    /// A path stroked with `width` drawing units.
    pub(super) fn stroke(&self, width: f32, color: Hsla) -> Contour<'_> {
        Contour {
            placed: *self,
            path: PathBuilder::stroke(self.geometry.length(width)),
            color,
        }
    }

    /// A filled circle of `radius` drawing units.
    pub(super) fn disc(&self, centre: (f32, f32), radius: f32, color: Hsla) -> Shape {
        paint::disc(self.point(centre), self.geometry.length(radius), color)
    }

    /// A circle of `radius` drawing units, stroked with `width` of them.
    pub(super) fn ring(&self, centre: (f32, f32), radius: f32, width: f32, color: Hsla) -> Shape {
        paint::ring(
            self.point(centre),
            self.geometry.length(radius),
            self.geometry.length(width),
            color,
        )
    }

    /// A straight line with round caps, as SVG's `stroke-linecap: round` draws
    /// it.
    pub(super) fn round_line(
        &self,
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        color: Hsla,
    ) -> Vec<Shape> {
        self.round_polyline(&[from, to], width, color)
    }

    /// A polyline with round caps and joins.
    pub(super) fn round_polyline(
        &self,
        points: &[(f32, f32)],
        width: f32,
        color: Hsla,
    ) -> Vec<Shape> {
        let mapped: Vec<Point<Pixels>> = points.iter().map(|at| self.point(*at)).collect();
        paint::round_polyline(&mapped, self.geometry.length(width), color)
    }

    /// A rectangle with `radius` rounded corners, filled with `color`.
    ///
    /// SVG draws `rx` as a quarter ellipse on each corner; every rectangle in
    /// the crab has equal corners, so one radius describes them all.
    pub(super) fn rounded_box(
        &self,
        min: (f32, f32),
        size: (f32, f32),
        radius: f32,
        color: Hsla,
    ) -> Shape {
        corners(self.fill(color), min, size, radius).close().shape()
    }

    /// The outline of a rounded rectangle, stroked with `width` units.
    pub(super) fn rounded_outline(
        &self,
        min: (f32, f32),
        size: (f32, f32),
        radius: f32,
        width: f32,
        color: Hsla,
    ) -> Shape {
        corners(self.stroke(width, color), min, size, radius)
            .close()
            .shape()
    }
}

/// Walks a contour around a rounded rectangle.
fn corners(contour: Contour<'_>, min: (f32, f32), size: (f32, f32), radius: f32) -> Contour<'_> {
    let (x, y) = min;
    let (width, height) = size;
    let r = radius.clamp(0.0, width.min(height) / 2.0);
    if r <= 0.0 {
        return contour
            .move_to((x, y))
            .line_to((x + width, y))
            .line_to((x + width, y + height))
            .line_to((x, y + height));
    }
    contour
        .move_to((x + r, y))
        .line_to((x + width - r, y))
        .arc_to(r, false, true, (x + width, y + r))
        .line_to((x + width, y + height - r))
        .arc_to(r, false, true, (x + width - r, y + height))
        .line_to((x + r, y + height))
        .arc_to(r, false, true, (x, y + height - r))
        .line_to((x, y + r))
        .arc_to(r, false, true, (x + r, y))
}

/// A path being built in drawing units, mapped to the window as it is written.
pub(super) struct Contour<'a> {
    placed: Placed<'a>,
    path: PathBuilder,
    color: Hsla,
}

impl Contour<'_> {
    /// Starts a sub-path at `at`.
    pub(super) fn move_to(mut self, at: (f32, f32)) -> Self {
        self.path.move_to(self.placed.point(at));
        self
    }

    /// Adds a straight segment to `at`.
    pub(super) fn line_to(mut self, at: (f32, f32)) -> Self {
        self.path.line_to(self.placed.point(at));
        self
    }

    /// Adds the SVG arc of `radius` ending at `at`: `A r r 0 large_arc sweep`.
    pub(super) fn arc_to(
        mut self,
        radius: f32,
        large_arc: bool,
        sweep: bool,
        at: (f32, f32),
    ) -> Self {
        let radii = point(
            self.placed.geometry.length(radius),
            self.placed.geometry.length(radius),
        );
        self.path
            .arc_to(radii, px(0.0), large_arc, sweep, self.placed.point(at));
        self
    }

    /// Closes the current sub-path.
    pub(super) fn close(mut self) -> Self {
        self.path.close();
        self
    }

    /// Tessellates the contour into a paintable shape.
    pub(super) fn shape(self) -> Shape {
        paint::shape_of(self.path, self.color)
    }
}
