//! The preview scrolls the tab viewport only for the lifetime of a native drag.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, EntityId, Pixels, ScrollHandle, Stateful, Window, div, px};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::app::window::chrome::motion::{Motion, Placement, destination};
use crate::app_window::chrome::island_cutout::IslandHoles;

#[derive(Default)]
pub(in crate::app::window) struct DragLayout {
    pub(in crate::app::window) gesture: Rc<Cell<Option<(usize, Pixels)>>>,
    pub(in crate::app::window) pane_gesture: Rc<Cell<Option<usize>>>,
    pub(in crate::app::window) grip_hover: Rc<Cell<Option<usize>>>,
    /// Whether the pointer is over the grip root, which holds the bar.
    pub(in crate::app::window) grip_hover_root: Rc<Cell<bool>>,
    /// Whether the pointer is over the floating action row.
    pub(in crate::app::window) grip_hover_actions: Rc<Cell<bool>>,
    /// Generation token that cancels a pending hover-hide.
    pub(in crate::app::window) grip_hover_token: Rc<Cell<u64>>,
    pub(in crate::app::window) grip_pinned: Rc<Cell<Option<usize>>>,
    press_x: Rc<Cell<Pixels>>,
    pub(in crate::app::window) motion: Motion,
    /// The cutout holes the split panes record for the frame being drawn.
    pub(in crate::app::window) island_holes: RefCell<Option<IslandHoles>>,
}

pub(in crate::app::window) struct TabDrag {
    pub(in crate::app::window) owner: EntityId,
    pub(in crate::app::window) id: usize,
}

/// A pane picked up by its grip, which may move into another split or card.
pub(in crate::app::window) struct PaneDrag {
    pub(in crate::app::window) owner: EntityId,
    pub(in crate::app::window) id: usize,
}

struct Preview {
    title: String,
    theme: Theme,
}

fn edge_step(position: Pixels, width: Pixels) -> Pixels {
    let edge = px(40.).min(width * 0.5);
    if edge <= px(0.) || position < px(0.) || position > width {
        return px(0.);
    }
    let near_left = (edge - position).max(px(0.));
    let near_right = (edge - (width - position)).max(px(0.));
    px(14. * f32::from(near_left - near_right) / f32::from(edge))
}

impl Prototype {
    pub(in crate::app::window) fn placement(&self, window: &Window) -> Option<Placement> {
        let (id, grab) = self.drag_layout.gesture.get()?;
        let cards = self.splits.card_active_ids();
        let source = cards.iter().position(|card| *card == id)?;
        let scroll = &self.overflow.handle;
        if !scroll.bounds().contains(&window.mouse_position()) {
            return None;
        }
        let slots = (0..cards.len())
            .map(|index| scroll.bounds_for_item(index))
            .collect::<Option<Vec<_>>>()?;
        let width = slots[source].size.width;
        let gap = slots
            .get(1)
            .map_or(px(0.), |second| second.left() - slots[0].right());
        let first = slots.first()?.left();
        let left = (window.mouse_position().x - scroll.offset().x - grab)
            .clamp(first, (slots.last()?.right() - width).max(first));
        let centres = slots
            .iter()
            .map(|slot| f32::from(slot.center().x))
            .collect::<Vec<_>>();
        Some(Placement {
            source,
            target: destination(&centres, source, left.into(), (left + width).into()),
            span: (width + gap).into(),
        })
    }
}

pub(in crate::app::window) fn advance_scroll(scroll: &ScrollHandle, window: &Window) {
    window.request_animation_frame();
    let bounds = scroll.bounds();
    let pointer = window.mouse_position();
    if bounds.contains(&pointer) {
        let mut offset = scroll.offset();
        let step = edge_step(pointer.x - bounds.left(), bounds.size.width);
        let next = (offset.x + step).clamp(-scroll.max_offset().x, px(0.));
        if offset.x != next {
            offset.x = next;
            scroll.set_offset(offset);
        }
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(30.))
            .max_w(px(220.))
            .px_2()
            .rounded_md()
            .bg(hsla(self.theme.colors.tab_active, 0.92))
            .text_color(hsla(self.theme.colors.foreground, 1.))
            .text_sm()
            .truncate()
            .child(self.title.clone())
    }
}

pub(in crate::app::window) fn reorderable(
    item: Stateful<Div>,
    id: usize,
    title: String,
    theme: Theme,
    layout: &DragLayout,
    cx: &Context<Prototype>,
) -> Stateful<Div> {
    let owner = cx.entity_id();
    let gesture = layout.gesture.clone();
    let pane_gesture = layout.pane_gesture.clone();
    let press = layout.press_x.clone();
    let start = press.clone();
    item.on_mouse_down(gpui_kit::MouseButton::Left, move |event, window, _| {
        press.set(event.position.x);
        window.prevent_default()
    })
    .on_drag(TabDrag { owner, id }, move |_, grab, window, cx| {
        gesture.set(Some((id, grab.x + start.get() - window.mouse_position().x)));
        pane_gesture.set(None);
        cx.notify(owner);
        cx.new(|_| Preview {
            title: title.clone(),
            theme,
        })
    })
}

pub(in crate::app::window) fn drop_target(strip: Div, cx: &Context<Prototype>) -> Div {
    strip
        .on_drop(cx.listener(|this, drag: &TabDrag, window, cx| {
            if drag.owner == cx.entity_id()
                && let Some(placement) = this.placement(window)
            {
                let target = this.splits.card_active_ids().get(placement.target).copied();
                if let Some(target) = target {
                    this.move_card(drag.id, target, cx);
                }
            }
            this.drag_layout.gesture.set(None);
            this.drag_layout.pane_gesture.set(None);
            this.drag_layout.motion = Motion::default();
            cx.notify();
        }))
        .on_drop(cx.listener(|this, drag: &PaneDrag, window, cx| {
            this.drag_layout.pane_gesture.set(None);
            this.drag_layout.gesture.set(None);
            if drag.owner == cx.entity_id() {
                this.move_pane_to_new_tab(drag.id, window, cx);
            }
            cx.notify();
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_steps_are_bounded_and_only_apply_inside_the_edges() {
        let step = |position| edge_step(px(position), px(200.));
        assert_eq!(step(0.), px(14.));
        assert_eq!(step(20.), px(7.));
        assert_eq!(step(190.), px(-10.5));
        for stationary in [-1., 40., 110., 160., 201.] {
            assert_eq!(step(stationary), px(0.));
        }
    }
}

#[cfg(test)]
mod window_tests;
