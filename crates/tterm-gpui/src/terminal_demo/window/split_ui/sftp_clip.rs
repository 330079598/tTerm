//! Clip the terminal beneath an open SFTP drawer without moving it.
//!
//! GPUI runs prepaint for the whole tree before any element paints, so the
//! drawer records its top edge during prepaint and the terminal reads that
//! edge while painting. The terminal keeps its full layout bounds, so its
//! PTY size never changes; only the pixels under the drawer are masked out.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, ContentMask, Element, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window, px, size,
};

/// The shared slot between the drawer and the terminal behind it.
pub(in crate::terminal_demo::window) type TopEdgeSlot = Rc<Cell<Option<Pixels>>>;

/// Creates a slot that records the drawer's top edge for one frame.
pub(super) fn new_top_edge_slot() -> TopEdgeSlot {
    Rc::new(Cell::new(None))
}

/// Wraps `child` so its laid-out top edge is recorded in `slot` during
/// prepaint, leaving its layout untouched.
pub(in crate::terminal_demo::window) fn track_top_edge(
    child: impl IntoElement,
    slot: TopEdgeSlot,
) -> impl IntoElement {
    TrackTopEdge {
        child: child.into_any_element(),
        slot,
    }
}

/// Wraps `child` so its paint is clipped below the edge recorded in `slot`,
/// while its layout bounds stay exactly as they were.
pub(super) fn clip_below_edge(child: impl IntoElement, slot: TopEdgeSlot) -> impl IntoElement {
    ClipBelowEdge {
        child: child.into_any_element(),
        slot,
    }
}

struct TrackTopEdge {
    child: AnyElement,
    slot: TopEdgeSlot,
}

impl IntoElement for TrackTopEdge {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TrackTopEdge {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui_kit::ElementId> {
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
        self.slot.set(Some(bounds.origin.y));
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

struct ClipBelowEdge {
    child: AnyElement,
    slot: TopEdgeSlot,
}

impl IntoElement for ClipBelowEdge {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ClipBelowEdge {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui_kit::ElementId> {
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
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(top_y) = self.slot.get()
            && top_y < bounds.bottom()
        {
            let clip_height = (top_y - bounds.origin.y).max(px(0.0));
            let mask = ContentMask {
                bounds: Bounds {
                    origin: bounds.origin,
                    size: size(bounds.size.width, clip_height),
                },
            };
            window.with_content_mask(Some(mask), |window| self.child.paint(window, cx));
        } else {
            self.child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TopEdgeSlot, clip_below_edge, new_top_edge_slot, track_top_edge};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
        VisualTestContext, Window, div, px,
    };

    const EDGE: f32 = 40.0;

    struct ClipProbe {
        slot: TopEdgeSlot,
    }

    impl Render for ClipProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size_full()
                .child(clip_below_edge(
                    div()
                        .debug_selector(|| "clip-child".to_string())
                        .absolute()
                        .inset_0(),
                    self.slot.clone(),
                ))
                .child(track_top_edge(
                    div()
                        .debug_selector(|| "tracked-edge".to_string())
                        .absolute()
                        .top(px(EDGE))
                        .left_0()
                        .right_0()
                        .bottom_0(),
                    self.slot.clone(),
                ))
        }
    }

    fn probe(cx: &mut TestAppContext) -> (TopEdgeSlot, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let slot = new_top_edge_slot();
        let probe_slot = slot.clone();
        let (_root, visual) = cx.add_window_view(move |_, _| ClipProbe { slot: probe_slot });
        visual.update(|window, cx| window.render_frame(cx));
        (slot, visual)
    }

    #[gpui_kit::test]
    fn the_tracked_element_records_its_top_edge(cx: &mut TestAppContext) {
        let (slot, visual) = probe(cx);
        let recorded = slot.get().expect("prepaint records the top edge");
        assert!((f32::from(recorded) - EDGE).abs() < 0.5);
        let edge = visual
            .debug_bounds("tracked-edge")
            .expect("the tracked element is laid out");
        assert!((f32::from(edge.origin.y) - EDGE).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn clipping_keeps_the_child_layout_bounds_intact(cx: &mut TestAppContext) {
        let (slot, visual) = probe(cx);
        let viewport = visual.update(|window, _| window.viewport_size());
        let child = visual
            .debug_bounds("clip-child")
            .expect("the clipped child is laid out");
        assert!((f32::from(child.origin.x) - 0.0).abs() < 0.5);
        assert!((f32::from(child.origin.y) - 0.0).abs() < 0.5);
        assert!((f32::from(child.size.width) - f32::from(viewport.width)).abs() < 0.5);
        assert!((f32::from(child.size.height) - f32::from(viewport.height)).abs() < 0.5);
        assert!(
            slot.get().is_some(),
            "the drawer edge is recorded before paint runs"
        );
    }
}
