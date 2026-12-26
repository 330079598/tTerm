//! The preview scrolls the tab viewport only for the lifetime of a native drag.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, DispatchPhase, Div, EntityId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, ScrollHandle, Stateful, Subscription, Window, canvas,
    div, px,
};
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
    /// Whether the latest pointer event reported the left mouse button held.
    pub(in crate::app::window) left_button_pressed: Rc<Cell<bool>>,
    /// Monotonic counter bumped on each left-button press in this window so a
    /// stale GPUI `pending_mouse_down` from an earlier interrupted click cannot
    /// fire on a later unrelated press.
    pub(in crate::app::window) press_generation: Rc<Cell<u64>>,
    /// The press generation that landed on a draggable tab or pane grip and
    /// has not yet been released or invalidated by focus loss.
    pub(in crate::app::window) armed_press: Rc<Cell<Option<u64>>>,
    /// Window-activation observer that cancels stale internal drags on blur.
    activation_guard: Option<Subscription>,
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

impl DragLayout {
    /// Marks the current left-button press as belonging to a draggable tab or
    /// pane grip.
    pub(in crate::app::window) fn arm_current_press(&self) {
        self.armed_press.set(Some(self.press_generation.get()));
    }

    /// Clears the internal tab and pane drag state, returning whether a drag
    /// was active.
    pub(in crate::app::window) fn clear_internal_drag(&mut self) -> bool {
        let had_tab = self.gesture.take().is_some();
        let had_pane = self.pane_gesture.take().is_some();
        if had_tab {
            self.motion = Motion::default();
        }
        had_tab || had_pane
    }
}

/// Cancels a drag that GPUI started from a stale `pending_mouse_down` after
/// the left button was already released, before the next frame paints.
pub(in crate::app::window) fn cancel_stale_drag_start(window: &Window, cx: &mut App) {
    window.defer(cx, |window, cx| {
        cx.stop_active_drag(window);
    });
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
    hidden: bool,
}

impl Preview {
    fn hidden(theme: Theme) -> Self {
        Self {
            title: String::new(),
            theme,
            hidden: true,
        }
    }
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
    /// Installs a window-activation observer that cancels any active tab or
    /// pane drag and disarms pending drag presses when the window loses focus.
    pub(in crate::app::window) fn install_drag_guard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag_layout.activation_guard.is_some() {
            return;
        }
        let subscription = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.drag_layout.left_button_pressed.set(false);
                this.drag_layout.armed_press.set(None);
                this.cancel_internal_drag(window, cx);
            }
        });
        self.drag_layout.activation_guard = Some(subscription);
    }

    /// Cancels an active tab or pane drag owned by this window without
    /// touching external drops such as files dragged from the OS shell.
    pub(in crate::app::window) fn cancel_internal_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.drag_layout.clear_internal_drag() {
            return false;
        }
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    /// Registers capture-phase pointer listeners for the whole window so a
    /// missed mouse-up (for example from Windows non-client hit testing or
    /// lost capture) cannot leave a tab or pane drag stuck to the cursor.
    pub(in crate::app::window) fn drag_pointer_guard(&self, cx: &Context<Self>) -> AnyElement {
        let left_pressed = self.drag_layout.left_button_pressed.clone();
        let press_generation = self.drag_layout.press_generation.clone();
        let armed_press = self.drag_layout.armed_press.clone();
        let tab_gesture = self.drag_layout.gesture.clone();
        let pane_gesture = self.drag_layout.pane_gesture.clone();
        let owner = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let down_pressed = left_pressed.clone();
                let down_generation = press_generation.clone();
                let down_armed = armed_press.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        down_generation.set(down_generation.get().wrapping_add(1));
                        down_armed.set(None);
                        down_pressed.set(true);
                    }
                });
                let up_pressed = left_pressed.clone();
                let up_armed = armed_press.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        up_pressed.set(false);
                        up_armed.set(None);
                    }
                });
                let move_pressed = left_pressed.clone();
                let move_armed = armed_press.clone();
                let move_tab_gesture = tab_gesture.clone();
                let move_pane_gesture = pane_gesture.clone();
                let move_owner = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let pressed = event.pressed_button == Some(MouseButton::Left);
                    move_pressed.set(pressed);
                    if !pressed {
                        move_armed.set(None);
                        if move_tab_gesture.get().is_some() || move_pane_gesture.get().is_some() {
                            let _ = move_owner.update(cx, |this, cx| {
                                this.cancel_internal_drag(window, cx);
                            });
                        }
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size(px(0.))
        .into_any_element()
    }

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
        if self.hidden {
            return div();
        }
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
    let left_pressed = layout.left_button_pressed.clone();
    let down_generation = layout.press_generation.clone();
    let down_armed = layout.armed_press.clone();
    let drag_generation = layout.press_generation.clone();
    let drag_armed = layout.armed_press.clone();
    let press = layout.press_x.clone();
    let start = press.clone();
    item.on_mouse_down(gpui_kit::MouseButton::Left, move |event, window, _| {
        press.set(event.position.x);
        down_armed.set(Some(down_generation.get()));
        window.prevent_default()
    })
    .on_drag(TabDrag { owner, id }, move |_, grab, window, cx| {
        if !left_pressed.get() || drag_armed.get() != Some(drag_generation.get()) {
            cancel_stale_drag_start(window, cx);
            return cx.new(|_| Preview::hidden(theme));
        }
        gesture.set(Some((id, grab.x + start.get() - window.mouse_position().x)));
        pane_gesture.set(None);
        cx.notify(owner);
        cx.new(|_| Preview {
            title: title.clone(),
            theme,
            hidden: false,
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
