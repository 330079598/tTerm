//! Scrollable viewports with an overlay scrollbar drawn by `gpui-base`.
//!
//! The caller's `Stateful<Div>` stays the actual scroll viewport so its
//! identity, debug selectors and child bounds remain unchanged. The scrollbar
//! is placed beside it in a relative wrapper, never inside the scrolled
//! element, because a parent scroll container would otherwise fold the
//! scrollbar into its own content size and scroll-to-item bounds.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarAxis, ScrollbarHandle};
use gpui_kit::{
    Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    ScrollHandle, SizeRefinement, Stateful, StatefulInteractiveElement as _, StyleRefinement,
    Styled as _, Window, div, px,
};

/// Builds a vertical overlay scrollbar for a container that already has a
/// positioned wrapper, such as a `uniform_list` parent.
pub fn vertical_scrollbar<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
) -> Scrollbar {
    Scrollbar::vertical(handle).id(id)
}

/// Builds a horizontal overlay scrollbar for a positioned wrapper.
pub fn horizontal_scrollbar<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
) -> Scrollbar {
    Scrollbar::horizontal(handle).id(id)
}

/// Builds overlay scrollbars for both axes for a positioned wrapper.
pub fn both_scrollbars<H: ScrollbarHandle + Clone>(
    id: impl Into<ElementId>,
    handle: &H,
) -> Scrollbar {
    Scrollbar::new(handle).axis(ScrollbarAxis::Both).id(id)
}

/// A scroll viewport paired with its overlay scrollbar.
///
/// The wrapper carries the outer sizing styles so the inner element stays the
/// fixed viewport that the scroll handle measures and that debug bounds
/// assertions observe.
#[derive(IntoElement)]
pub struct ScrollContainer {
    id: ElementId,
    content: Stateful<Div>,
    scroll_handle: Option<ScrollHandle>,
    axis: ScrollbarAxis,
    stop_scroll_propagation: bool,
}

impl ScrollContainer {
    /// Wraps `content` with a vertical scrollbar backed by keyed internal
    /// scroll state for this `id`.
    pub fn with_vertical_scrollbar(
        id: impl Into<ElementId>,
        content: Stateful<Div>,
    ) -> ScrollContainer {
        ScrollContainer::new(id, content, ScrollbarAxis::Vertical, None)
    }

    /// Wraps `content` with a vertical scrollbar that shares `handle` with the
    /// caller.
    pub fn with_tracked_vertical_scrollbar(
        id: impl Into<ElementId>,
        handle: &ScrollHandle,
        content: Stateful<Div>,
    ) -> ScrollContainer {
        ScrollContainer::new(id, content, ScrollbarAxis::Vertical, Some(handle.clone()))
    }

    /// Wraps `content` with vertical and horizontal scrollbars backed by keyed
    /// internal scroll state for this `id`.
    pub fn with_both_scrollbars(
        id: impl Into<ElementId>,
        content: Stateful<Div>,
    ) -> ScrollContainer {
        ScrollContainer::new(id, content, ScrollbarAxis::Both, None)
    }

    /// Wraps `content` with vertical and horizontal scrollbars that share
    /// `handle` with the caller.
    pub fn with_tracked_both_scrollbars(
        id: impl Into<ElementId>,
        handle: &ScrollHandle,
        content: Stateful<Div>,
    ) -> ScrollContainer {
        ScrollContainer::new(id, content, ScrollbarAxis::Both, Some(handle.clone()))
    }

    /// Prevents wheel events from reaching outer scroll containers while this
    /// container actually has offset to scroll.
    pub fn stop_scroll_propagation(mut self) -> ScrollContainer {
        self.stop_scroll_propagation = true;
        self
    }

    fn new(
        id: impl Into<ElementId>,
        content: Stateful<Div>,
        axis: ScrollbarAxis,
        scroll_handle: Option<ScrollHandle>,
    ) -> ScrollContainer {
        ScrollContainer {
            id: id.into(),
            content,
            scroll_handle,
            axis,
            stop_scroll_propagation: false,
        }
    }
}

impl RenderOnce for ScrollContainer {
    fn render(self, window: &mut Window, cx: &mut gpui_kit::App) -> impl IntoElement {
        let ScrollContainer {
            id,
            mut content,
            scroll_handle,
            axis,
            stop_scroll_propagation,
        } = self;

        let handle = match scroll_handle {
            Some(handle) => handle,
            None => window
                .use_keyed_state(id.clone(), cx, |_, _| ScrollHandle::default())
                .read(cx)
                .clone(),
        };

        let styles = split_outer_styles(&mut content, axis);
        let definite_height = styles.definite_height;
        let fill_width = styles.fill_width;
        let mut wrapper = build_wrapper(styles, axis);

        if definite_height {
            content = content.w_full().flex_1().min_h(px(0.0));
            if axis.has_horizontal() {
                content = content.min_w(px(0.0));
            }
        } else if fill_width {
            content = content.w_full();
        }

        content = match axis {
            ScrollbarAxis::Vertical => content.overflow_y_scroll(),
            ScrollbarAxis::Horizontal => content.overflow_x_scroll(),
            ScrollbarAxis::Both => content.overflow_scroll(),
        };
        content = content.track_scroll(&handle);

        if stop_scroll_propagation {
            let handle = handle.clone();
            wrapper = wrapper.on_scroll(move |_, _, cx| {
                let max_offset = handle.max_offset();
                let scrollable = match axis {
                    ScrollbarAxis::Vertical => max_offset.y > px(0.0),
                    ScrollbarAxis::Horizontal => max_offset.x > px(0.0),
                    ScrollbarAxis::Both => max_offset.x > px(0.0) || max_offset.y > px(0.0),
                };
                if scrollable {
                    cx.stop_propagation();
                }
            });
        }

        let scrollbar_id = (id, "scrollbar");
        wrapper.child(content).child(match axis {
            ScrollbarAxis::Vertical => vertical_scrollbar(scrollbar_id, &handle),
            ScrollbarAxis::Horizontal => horizontal_scrollbar(scrollbar_id, &handle),
            ScrollbarAxis::Both => both_scrollbars(scrollbar_id, &handle),
        })
    }
}

/// Outer styles lifted from the scroll viewport onto its relative wrapper.
struct WrapperStyles {
    style: StyleRefinement,
    definite_height: bool,
    fill_width: bool,
}

/// Moves sizing that places the scroll area in its parent onto the wrapper.
///
/// A definite or flex-grown height lets the inner viewport fill the wrapper
/// through `flex_1`, while an auto-height box keeps its `max_height` on the
/// inner viewport so short content sizes naturally and tall content clips and
/// scrolls at that limit.
fn split_outer_styles(content: &mut Stateful<Div>, axis: ScrollbarAxis) -> WrapperStyles {
    let mut inner = std::mem::take(content.style());

    // Positioning stays with the outer box after wrapping so an absolutely
    // positioned scroll area still lands at its parent's inset.
    let position = inner.position.take();
    let inset = std::mem::take(&mut inner.inset);

    let definite_height = inner.size.height.is_some() || inner.flex_grow.is_some();
    let (wrapper, fixed_width) = if definite_height {
        let wrapper = StyleRefinement {
            position,
            inset,
            size: std::mem::take(&mut inner.size),
            min_size: std::mem::take(&mut inner.min_size),
            max_size: std::mem::take(&mut inner.max_size),
            flex_grow: inner.flex_grow.take(),
            flex_shrink: inner.flex_shrink.take(),
            flex_basis: inner.flex_basis.take(),
            align_self: inner.align_self.take(),
            margin: std::mem::take(&mut inner.margin),
            ..StyleRefinement::default()
        };
        let fixed_width = wrapper.size.width.is_some();
        (wrapper, fixed_width)
    } else {
        let width = inner.size.width.take();
        let fixed_width = width.is_some();
        // An auto-width horizontal scroller keeps its maximum width on the
        // inner viewport, mirroring the auto-height vertical case.
        let max_width = if !axis.has_horizontal() || fixed_width {
            inner.max_size.width.take()
        } else {
            None
        };
        let wrapper = StyleRefinement {
            position,
            inset,
            size: SizeRefinement {
                width,
                height: None,
            },
            min_size: std::mem::take(&mut inner.min_size),
            max_size: SizeRefinement {
                width: max_width,
                height: None,
            },
            flex_shrink: inner.flex_shrink.take(),
            align_self: inner.align_self.take(),
            margin: std::mem::take(&mut inner.margin),
            ..StyleRefinement::default()
        };
        (wrapper, fixed_width)
    };

    *content.style() = inner;
    WrapperStyles {
        style: wrapper,
        definite_height,
        fill_width: fixed_width,
    }
}

/// Builds the relative flex wrapper that hosts the viewport and scrollbar.
fn build_wrapper(styles: WrapperStyles, axis: ScrollbarAxis) -> Div {
    let mut wrapper = div().relative().flex().flex_col();
    let keep_min_height = styles.style.min_size.height.is_some();
    let keep_min_width = styles.style.min_size.width.is_some();
    {
        let style = wrapper.style();
        if styles.style.position.is_some() {
            style.position = styles.style.position;
        }
        style.inset = styles.style.inset;
        style.size = styles.style.size;
        style.min_size = styles.style.min_size;
        style.max_size = styles.style.max_size;
        style.flex_grow = styles.style.flex_grow;
        style.flex_shrink = styles.style.flex_shrink;
        style.flex_basis = styles.style.flex_basis;
        style.align_self = styles.style.align_self;
        style.margin = styles.style.margin;
    }

    // Explicit zero minimums let a flex item shrink around its scrollable
    // child instead of being held open by content-sized automatic minima.
    if axis.has_vertical() && !keep_min_height {
        wrapper = wrapper.min_h(px(0.0));
    }
    if axis.has_horizontal() && !keep_min_width {
        wrapper = wrapper.min_w(px(0.0));
    }
    wrapper
}

#[cfg(test)]
mod tests;
