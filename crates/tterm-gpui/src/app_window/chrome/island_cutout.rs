//! Paints the islands ground around the cards and leaves their interiors open.
//!
//! GPUI runs prepaint for the whole tree before any element paints, so every
//! rounded card records its exact bounds during prepaint and the ground path
//! is painted afterwards with an even-odd fill that cuts those bounds out.
//! The cards themselves keep their layout bounds and tint the blur once.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, FillOptions, FillRule, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, Path, PathBuilder, PathStyle, Pixels, Point, Style,
    Window, point, px, relative, size,
};

/// The bounds of every floating card in the frame being drawn.
pub(crate) type IslandHoles = Rc<RefCell<Vec<Bounds<Pixels>>>>;

/// Creates an empty hole list for one frame.
pub(crate) fn new_island_holes() -> IslandHoles {
    Rc::new(RefCell::new(Vec::new()))
}

/// Wraps `child` so its laid-out bounds become a cutout hole, leaving its
/// layout completely untouched.
pub(crate) fn record_island_hole(child: impl IntoElement, holes: IslandHoles) -> impl IntoElement {
    IslandHoleRecorder {
        child: child.into_any_element(),
        holes,
    }
}

/// Paints `color` over the parent's bounds except for the recorded holes.
pub(crate) fn island_cutout_backdrop(
    color: Hsla,
    radius: f32,
    holes: IslandHoles,
) -> impl IntoElement {
    IslandCutoutBackdrop {
        color,
        radius,
        holes,
    }
}

struct IslandHoleRecorder {
    child: AnyElement,
    holes: IslandHoles,
}

impl Element for IslandHoleRecorder {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.holes.borrow_mut().push(bounds);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

struct IslandCutoutBackdrop {
    color: Hsla,
    radius: f32,
    holes: IslandHoles,
}

impl Element for IslandCutoutBackdrop {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
        // Clear any bounds recorded on an earlier frame before sibling cards
        // run their prepaint, so even-odd cutouts never see duplicate holes.
        self.holes.borrow_mut().clear();
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let holes = self.holes.borrow();
        if let Some(path) = cutout_path(bounds, self.radius, &holes) {
            window.paint_path(path, self.color);
        }
    }
}

fn cutout_path(bounds: Bounds<Pixels>, radius: f32, holes: &[Bounds<Pixels>]) -> Option<Path> {
    let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::EvenOdd,
    }));
    append_rect(&mut builder, bounds);
    let mut emitted = Vec::with_capacity(holes.len());
    for hole in holes {
        let hole = bounds.intersect(hole);
        let width = f32::from(hole.size.width);
        let height = f32::from(hole.size.height);
        if width <= 0.0 || height <= 0.0 || emitted.contains(&hole) {
            continue;
        }
        emitted.push(hole);
        let clamped = radius.clamp(0.0, (width / 2.0).min(height / 2.0));
        if clamped <= 0.0 {
            append_rect(&mut builder, hole);
        } else {
            append_rounded_rect(&mut builder, hole, clamped);
        }
    }
    builder.build().ok()
}

fn append_rect(builder: &mut PathBuilder, bounds: Bounds<Pixels>) {
    let (left, top, right, bottom) = edges(bounds);
    builder.move_to(point_px(left, top));
    builder.line_to(point_px(right, top));
    builder.line_to(point_px(right, bottom));
    builder.line_to(point_px(left, bottom));
    builder.close();
}

fn append_rounded_rect(builder: &mut PathBuilder, bounds: Bounds<Pixels>, radius: f32) {
    let (left, top, right, bottom) = edges(bounds);
    let r = radius;
    builder.move_to(point_px(left + r, top));
    builder.line_to(point_px(right - r, top));
    builder.arc_to(
        point_px(r, r),
        px(0.0),
        false,
        true,
        point_px(right, top + r),
    );
    builder.line_to(point_px(right, bottom - r));
    builder.arc_to(
        point_px(r, r),
        px(0.0),
        false,
        true,
        point_px(right - r, bottom),
    );
    builder.line_to(point_px(left + r, bottom));
    builder.arc_to(
        point_px(r, r),
        px(0.0),
        false,
        true,
        point_px(left, bottom - r),
    );
    builder.line_to(point_px(left, top + r));
    builder.arc_to(
        point_px(r, r),
        px(0.0),
        false,
        true,
        point_px(left + r, top),
    );
    builder.close();
}

fn edges(bounds: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    let left = f32::from(bounds.origin.x);
    let top = f32::from(bounds.origin.y);
    (
        left,
        top,
        left + f32::from(bounds.size.width),
        top + f32::from(bounds.size.height),
    )
}

fn point_px(x: f32, y: f32) -> Point<Pixels> {
    point(px(x), px(y))
}

#[cfg(test)]
mod tests {
    use super::{
        IslandHoles, cutout_path, island_cutout_backdrop, new_island_holes, record_island_hole,
    };
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Bounds, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
        TestAppContext, Window, div, point, px, size,
    };

    struct HoleProbe {
        holes: IslandHoles,
    }

    impl Render for HoleProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let holes = self.holes.clone();
            div()
                .relative()
                .size_full()
                .child(island_cutout_backdrop(
                    gpui_kit::black(),
                    8.0,
                    holes.clone(),
                ))
                .child(record_island_hole(
                    div()
                        .debug_selector(|| "island-card-a".to_string())
                        .absolute()
                        .left(px(10.0))
                        .top(px(5.0))
                        .size(px(80.0)),
                    holes.clone(),
                ))
                .child(record_island_hole(
                    div()
                        .debug_selector(|| "island-card-b".to_string())
                        .absolute()
                        .left(px(120.0))
                        .top(px(5.0))
                        .size(px(80.0)),
                    holes,
                ))
        }
    }

    struct SingleHoleProbe {
        holes: IslandHoles,
    }

    impl Render for SingleHoleProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.holes.borrow_mut().clear();
            div().relative().size_full().child(record_island_hole(
                div()
                    .debug_selector(|| "island-single".to_string())
                    .absolute()
                    .left(px(10.0))
                    .top(px(5.0))
                    .size(px(80.0)),
                self.holes.clone(),
            ))
        }
    }

    #[gpui_kit::test]
    fn a_single_card_records_its_hole_without_changing_layout(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let holes = new_island_holes();
        let probe_holes = holes.clone();
        let (_root, visual) =
            cx.add_window_view(move |_, _| SingleHoleProbe { holes: probe_holes });
        visual.update(|window, cx| window.render_frame(cx));

        let recorded = holes.borrow().clone();
        assert_eq!(recorded.len(), 1, "the single card records its bounds");
        let card = visual
            .debug_bounds("island-single")
            .expect("the single card keeps its layout");
        assert!((f32::from(card.origin.x) - 10.0).abs() < 0.5);
        assert!((f32::from(card.origin.y) - 5.0).abs() < 0.5);
        assert!((f32::from(card.origin.x) - f32::from(recorded[0].origin.x)).abs() < 0.5);
        assert!((f32::from(card.origin.y) - f32::from(recorded[0].origin.y)).abs() < 0.5);
        assert!((f32::from(card.size.width) - f32::from(recorded[0].size.width)).abs() < 0.5);
        assert!((f32::from(card.size.height) - f32::from(recorded[0].size.height)).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn one_card_and_a_split_record_every_hole_without_changing_layout(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let holes = new_island_holes();
        let probe_holes = holes.clone();
        let (_root, visual) = cx.add_window_view(move |_, _| HoleProbe { holes: probe_holes });
        visual.update(|window, cx| window.render_frame(cx));

        let recorded = holes.borrow().clone();
        assert_eq!(recorded.len(), 2, "both split cards record their bounds");
        for (selector, hole) in [
            ("island-card-a", recorded[0]),
            ("island-card-b", recorded[1]),
        ] {
            let laid_out = visual
                .debug_bounds(selector)
                .expect("the wrapped card keeps its layout");
            assert!((f32::from(laid_out.origin.x) - f32::from(hole.origin.x)).abs() < 0.5);
            assert!((f32::from(laid_out.origin.y) - f32::from(hole.origin.y)).abs() < 0.5);
            assert!((f32::from(laid_out.size.width) - f32::from(hole.size.width)).abs() < 0.5);
            assert!((f32::from(laid_out.size.height) - f32::from(hole.size.height)).abs() < 0.5);
        }
        let first = visual.debug_bounds("island-card-a").expect("first card");
        let second = visual.debug_bounds("island-card-b").expect("second card");
        assert!((f32::from(first.origin.x) - 10.0).abs() < 0.5);
        assert!((f32::from(second.origin.x) - 120.0).abs() < 0.5);
    }

    fn path_endpoints(path: &super::Path) -> Vec<(f32, f32)> {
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

    fn path_bounds(path: &super::Path) -> Bounds<super::Pixels> {
        let points = path_endpoints(path);
        let &(first_x, first_y) = points.first().expect("path has at least one curve");
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first_x, first_y, first_x, first_y);
        for &(x, y) in &points[1..] {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        Bounds::new(
            point(px(min_x), px(min_y)),
            size(px(max_x - min_x), px(max_y - min_y)),
        )
    }

    #[test]
    fn the_even_odd_cutout_path_builds_for_one_and_two_cards() {
        let frame = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(300.0)));
        let one = [Bounds::new(
            point(px(6.0), px(6.0)),
            size(px(388.0), px(288.0)),
        )];
        let two = [
            Bounds::new(point(px(6.0), px(6.0)), size(px(180.0), px(288.0))),
            Bounds::new(point(px(206.0), px(6.0)), size(px(188.0), px(288.0))),
        ];
        let solid = cutout_path(frame, 8.0, &[]).expect("the outer rectangle builds");
        let single = cutout_path(frame, 8.0, &one).expect("one card hole builds");
        let split = cutout_path(frame, 8.0, &two).expect("two card holes build");
        for path in [&solid, &single, &split] {
            let endpoints = path_endpoints(path);
            assert!(!endpoints.is_empty());
            let bounds = path_bounds(path);
            assert!((f32::from(bounds.origin.x) - 0.0).abs() < 0.5);
            assert!((f32::from(bounds.origin.y) - 0.0).abs() < 0.5);
            assert!((f32::from(bounds.size.width) - 400.0).abs() < 0.5);
            assert!((f32::from(bounds.size.height) - 300.0).abs() < 0.5);
        }
        assert_ne!(
            path_endpoints(&single).len(),
            path_endpoints(&solid).len(),
            "the hole cuts the even-odd fill"
        );
        let zero = Bounds::new(point(px(100.0), px(100.0)), size(px(0.0), px(0.0)));
        assert!(
            cutout_path(frame, 8.0, &[zero]).is_some(),
            "a zero-sized hole is skipped without failing the path"
        );
    }
}
