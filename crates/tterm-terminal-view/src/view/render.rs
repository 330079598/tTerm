//! The view's element tree: the terminal element plus the link tooltip.
//!
//! The tree holds every listener the view reacts to. A hovered link adds the
//! pointing-hand cursor and one floating hint; nothing else changes, so an
//! idle pane renders the same tree it always did.

use gpui_kit::{
    Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Window, div,
};

use super::TerminalView;
use super::element::TerminalElement;

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_input_focus(window, cx);
        let tooltip = self.link.hovered().map(|link| self.link_tooltip(link));
        let hovered = tooltip.is_some();
        // The hover listener needs an element with state, so the root carries
        // an id derived from the view: one id per pane in a window.
        let id = ("Terminal", cx.entity().entity_id());
        let container = div()
            .id(id)
            .size_full()
            .key_context("Terminal")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_any_mouse_down(cx.listener(Self::on_pointer_down))
            .on_mouse_move(cx.listener(Self::on_pointer_move))
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up(
                gpui_kit::MouseButton::Right,
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up(
                gpui_kit::MouseButton::Middle,
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up_out(
                gpui_kit::MouseButton::Left,
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up_out(
                gpui_kit::MouseButton::Middle,
                cx.listener(Self::on_pointer_up),
            )
            .on_mouse_up_out(
                gpui_kit::MouseButton::Right,
                cx.listener(Self::on_pointer_up),
            )
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_hover(cx.listener(Self::on_hover_changed))
            .on_scroll(cx.listener(Self::on_wheel))
            .on_drop(cx.listener(Self::on_file_drop));
        // A hovered link keeps the pointer hand over the whole pane, which
        // matches how the other clients show a clickable link.
        let container = if hovered {
            container.cursor_pointer()
        } else {
            container
        };
        container
            .child(TerminalElement::new(cx.entity()))
            .children(tooltip)
    }
}
