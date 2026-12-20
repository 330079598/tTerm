use super::*;
use crate::sync_toolkit_theme;
use crate::tokens::palette::DARK;
use gpui_kit::{
    Bounds, Context, Modifiers, MouseButton, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    ScrollHandle, TestAppContext, UniformListScrollHandle, VisualTestContext, Window, div, point,
    px, uniform_list,
};

fn init(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.update(|cx| sync_toolkit_theme(DARK, cx));
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.draw(cx).clear(cx));
}

fn scroll_viewport(
    id: &'static str,
    marker: &'static str,
    width: f32,
    height: Option<f32>,
    max_height: Option<f32>,
    content_height: f32,
) -> Stateful<Div> {
    let mut viewport = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .w(px(width))
        .overflow_y_scroll();
    if let Some(height) = height {
        viewport = viewport.h(px(height));
    }
    if let Some(max_height) = max_height {
        viewport = viewport.max_h(px(max_height));
    }
    viewport.child(
        div()
            .id(marker)
            .debug_selector(move || marker.to_string())
            .w_full()
            .h(px(content_height))
            .flex_none(),
    )
}

fn drag_vertical_thumb(visual: &mut VisualTestContext, viewport: Bounds<Pixels>) {
    let start = point(
        viewport.origin.x + viewport.size.width - px(8.0),
        viewport.origin.y + px(20.0),
    );
    let end = start + point(px(0.0), px(40.0));
    visual.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    draw(visual);
    visual.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    draw(visual);
    visual.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw(visual);
}

fn wheel(visual: &mut VisualTestContext, position: Point<Pixels>) {
    visual.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0.0, -3.0)),
        ..Default::default()
    });
    draw(visual);
}

struct FixedProbe;

impl Render for FixedProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(20.0))
            .child(ScrollContainer::with_vertical_scrollbar(
                "fixed-container",
                scroll_viewport(
                    "fixed-viewport",
                    "fixed-marker",
                    200.0,
                    Some(120.0),
                    None,
                    600.0,
                ),
            ))
    }
}

#[gpui_kit::test]
fn definite_height_scrollbar_drags_and_keeps_viewport_bounds(cx: &mut TestAppContext) {
    init(cx);
    let (_, visual) = cx.add_window_view(|_, _| FixedProbe);
    draw(visual);

    let viewport = visual
        .debug_bounds("fixed-viewport")
        .expect("viewport is laid out");
    assert_eq!(f32::from(viewport.size.width), 200.0);
    assert_eq!(f32::from(viewport.size.height), 120.0);
    let before = visual
        .debug_bounds("fixed-marker")
        .expect("marker is laid out");

    drag_vertical_thumb(visual, viewport);

    let after = visual
        .debug_bounds("fixed-marker")
        .expect("marker is laid out");
    assert!(
        after.origin.y < before.origin.y,
        "dragging the thumb must scroll the content upward"
    );
    let viewport_after = visual
        .debug_bounds("fixed-viewport")
        .expect("viewport stays laid out");
    assert_eq!(viewport_after.origin, viewport.origin);
    assert_eq!(viewport_after.size, viewport.size);
}

struct AutoProbe {
    content_height: f32,
}

impl Render for AutoProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(20.0))
            .child(ScrollContainer::with_vertical_scrollbar(
                "auto-container",
                scroll_viewport(
                    "auto-viewport",
                    "auto-marker",
                    200.0,
                    None,
                    Some(120.0),
                    self.content_height,
                ),
            ))
    }
}

#[gpui_kit::test]
fn auto_height_caps_tall_content_and_scrolls(cx: &mut TestAppContext) {
    init(cx);
    let (_, visual) = cx.add_window_view(|_, _| AutoProbe {
        content_height: 600.0,
    });
    draw(visual);

    let viewport = visual
        .debug_bounds("auto-viewport")
        .expect("viewport is laid out");
    assert_eq!(f32::from(viewport.size.width), 200.0);
    assert_eq!(f32::from(viewport.size.height), 120.0);
    let before = visual
        .debug_bounds("auto-marker")
        .expect("marker is laid out");

    drag_vertical_thumb(visual, viewport);

    let after = visual
        .debug_bounds("auto-marker")
        .expect("marker is laid out");
    assert!(
        after.origin.y < before.origin.y,
        "the capped viewport must scroll its tall content"
    );
    let viewport_after = visual
        .debug_bounds("auto-viewport")
        .expect("viewport stays laid out");
    assert_eq!(viewport_after.size, viewport.size);
}

#[gpui_kit::test]
fn auto_height_shrinks_to_short_content_without_scrolling(cx: &mut TestAppContext) {
    init(cx);
    let (_, visual) = cx.add_window_view(|_, _| AutoProbe {
        content_height: 40.0,
    });
    draw(visual);

    let viewport = visual
        .debug_bounds("auto-viewport")
        .expect("viewport is laid out");
    assert_eq!(f32::from(viewport.size.width), 200.0);
    assert_eq!(f32::from(viewport.size.height), 40.0);
    let before = visual
        .debug_bounds("auto-marker")
        .expect("marker is laid out");

    wheel(
        visual,
        point(viewport.origin.x + px(20.0), viewport.origin.y + px(20.0)),
    );

    let after = visual
        .debug_bounds("auto-marker")
        .expect("marker is laid out");
    assert_eq!(
        after.origin.y, before.origin.y,
        "short auto-height content must not scroll"
    );
}

struct TrackedProbe {
    handle: ScrollHandle,
}

impl Render for TrackedProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(20.0))
            .child(ScrollContainer::with_tracked_vertical_scrollbar(
                "tracked-container",
                &self.handle,
                scroll_viewport(
                    "tracked-viewport",
                    "tracked-marker",
                    200.0,
                    Some(120.0),
                    None,
                    600.0,
                ),
            ))
    }
}

#[gpui_kit::test]
fn tracked_handle_shares_scroll_state_with_the_caller(cx: &mut TestAppContext) {
    init(cx);
    let handle = ScrollHandle::new();
    let handed = handle.clone();
    let (_, visual) = cx.add_window_view(move |_, _| TrackedProbe { handle: handed });
    draw(visual);

    let viewport = visual
        .debug_bounds("tracked-viewport")
        .expect("viewport is laid out");
    drag_vertical_thumb(visual, viewport);
    assert!(
        handle.offset().y < px(0.0),
        "thumb drag must update the caller's handle"
    );

    let before = visual
        .debug_bounds("tracked-marker")
        .expect("marker is laid out");
    let offset = handle.offset().y;
    handle.set_offset(point(px(0.0), offset - px(40.0)));
    draw(visual);
    let after = visual
        .debug_bounds("tracked-marker")
        .expect("marker is laid out");
    assert!(
        after.origin.y < before.origin.y,
        "scrolling the caller's handle must move the viewport content"
    );
}

struct NestedProbe {
    outer: ScrollHandle,
    inner: ScrollHandle,
    inner_tall: bool,
}

impl Render for NestedProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let inner_height = if self.inner_tall { 300.0 } else { 30.0 };
        div().size_full().p(px(20.0)).child(
            div()
                .id("outer-viewport")
                .debug_selector(|| "outer-viewport".to_string())
                .flex()
                .flex_col()
                .w(px(240.0))
                .h(px(140.0))
                .overflow_y_scroll()
                .track_scroll(&self.outer)
                .child(div().h(px(20.0)).flex_none())
                .child(
                    ScrollContainer::with_tracked_vertical_scrollbar(
                        "inner-container",
                        &self.inner,
                        scroll_viewport(
                            "inner-viewport",
                            "inner-marker",
                            200.0,
                            Some(60.0),
                            None,
                            inner_height,
                        )
                        .flex_none(),
                    )
                    .stop_scroll_propagation(),
                )
                .child(div().h(px(500.0)).flex_none()),
        )
    }
}

fn nested_wheel_point(visual: &mut VisualTestContext) -> Point<Pixels> {
    let outer = visual
        .debug_bounds("outer-viewport")
        .expect("outer viewport is laid out");
    point(outer.origin.x + px(60.0), outer.origin.y + px(50.0))
}

#[gpui_kit::test]
fn stop_scroll_propagation_keeps_wheel_on_overflowing_inner(cx: &mut TestAppContext) {
    init(cx);
    let outer = ScrollHandle::new();
    let inner = ScrollHandle::new();
    let outer_handed = outer.clone();
    let inner_handed = inner.clone();
    let (_, visual) = cx.add_window_view(move |_, _| NestedProbe {
        outer: outer_handed,
        inner: inner_handed,
        inner_tall: true,
    });
    draw(visual);

    let point = nested_wheel_point(visual);
    wheel(visual, point);

    assert!(
        inner.offset().y < px(0.0),
        "the overflowing inner container must scroll"
    );
    assert_eq!(
        outer.offset().y,
        px(0.0),
        "the outer container must not co-scroll while the inner one overflows"
    );
}

#[gpui_kit::test]
fn short_inner_lets_wheel_bubble_to_outer_scroll_container(cx: &mut TestAppContext) {
    init(cx);
    let outer = ScrollHandle::new();
    let inner = ScrollHandle::new();
    let outer_handed = outer.clone();
    let inner_handed = inner.clone();
    let (_, visual) = cx.add_window_view(move |_, _| NestedProbe {
        outer: outer_handed,
        inner: inner_handed,
        inner_tall: false,
    });
    draw(visual);

    let point = nested_wheel_point(visual);
    wheel(visual, point);

    assert!(
        outer.offset().y < px(0.0),
        "the outer container must receive the wheel when the inner has no overflow"
    );
    assert_eq!(
        inner.offset().y,
        px(0.0),
        "the short inner container must stay at rest"
    );
}

struct UniformProbe {
    handle: UniformListScrollHandle,
}

impl Render for UniformProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(20.0)).child(
            div()
                .relative()
                .w(px(200.0))
                .h(px(120.0))
                .child(
                    uniform_list("uniform-list", 30, |range, _window, _cx| {
                        range
                            .map(|index| {
                                div()
                                    .w_full()
                                    .h(px(24.0))
                                    .flex_none()
                                    .child(format!("Row {index}"))
                            })
                            .collect::<Vec<_>>()
                    })
                    .size_full()
                    .track_scroll(&self.handle),
                )
                .child(vertical_scrollbar("uniform-scrollbar", &self.handle)),
        )
    }
}

#[gpui_kit::test]
fn vertical_scrollbar_drags_a_uniform_list(cx: &mut TestAppContext) {
    init(cx);
    let handle = UniformListScrollHandle::new();
    let handed = handle.clone();
    let (_, visual) = cx.add_window_view(move |_, _| UniformProbe { handle: handed });
    draw(visual);

    let viewport = Bounds::new(
        point(px(20.0), px(20.0)),
        gpui_kit::size(px(200.0), px(120.0)),
    );
    drag_vertical_thumb(visual, viewport);

    let offset = handle.0.borrow().base_handle.offset();
    assert!(
        offset.y < px(0.0),
        "dragging the uniform list scrollbar thumb must scroll the list"
    );
}

struct BothProbe {
    handle: ScrollHandle,
}

impl Render for BothProbe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p(px(20.0))
            .child(ScrollContainer::with_tracked_both_scrollbars(
                "both-container",
                &self.handle,
                div()
                    .id("both-viewport")
                    .debug_selector(|| "both-viewport".to_string())
                    .flex()
                    .flex_col()
                    .w(px(200.0))
                    .h(px(120.0))
                    .overflow_scroll()
                    .child(div().w(px(600.0)).h(px(600.0)).flex_none()),
            ))
    }
}

#[gpui_kit::test]
fn both_scrollbars_scroll_their_own_axes(cx: &mut TestAppContext) {
    init(cx);
    let handle = ScrollHandle::new();
    let handed = handle.clone();
    let (_, visual) = cx.add_window_view(move |_, _| BothProbe { handle: handed });
    draw(visual);

    let viewport = visual
        .debug_bounds("both-viewport")
        .expect("viewport is laid out");
    assert_eq!(f32::from(viewport.size.width), 200.0);
    assert_eq!(f32::from(viewport.size.height), 120.0);

    drag_vertical_thumb(visual, viewport);
    assert!(handle.offset().y < px(0.0));
    assert_eq!(handle.offset().x, px(0.0));

    let horizontal_start = point(
        viewport.origin.x + px(20.0),
        viewport.origin.y + viewport.size.height - px(8.0),
    );
    let horizontal_end = horizontal_start + point(px(40.0), px(0.0));
    visual.simulate_mouse_down(horizontal_start, MouseButton::Left, Modifiers::default());
    draw(visual);
    visual.simulate_mouse_move(
        horizontal_end,
        Some(MouseButton::Left),
        Modifiers::default(),
    );
    draw(visual);
    visual.simulate_mouse_up(horizontal_end, MouseButton::Left, Modifiers::default());
    draw(visual);

    assert!(
        handle.offset().x < px(0.0),
        "dragging the horizontal scrollbar must scroll the x axis"
    );
}
