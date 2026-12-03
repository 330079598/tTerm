//! Dragging the drawer's left edge to resize it.
//!
//! The handle is a thin strip, so the move and release are heard on the
//! window, as the split sashes do, and the drag keeps working while the
//! pointer runs past the drawer's own bounds the way the WebView's does.

use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, MouseButton, MouseMoveEvent, MouseUpEvent, Stateful, Window, canvas, div, px,
};
use tterm_ui::tokens::gpui::hsla;

use super::panel::SftpDrawerView;
use super::state::DEFAULT_SFTP_DRAWER_WIDTH;

/// The drag target on the drawer's left edge.
pub const RESIZE_HANDLE_ID: &str = "sftp-drawer-resize";

/// Where a resize drag started, in window coordinates.
#[derive(Debug, Clone, Copy)]
pub(super) struct ResizeDrag {
    pub(super) start_x: f32,
    pub(super) start_width: f32,
}

impl SftpDrawerView {
    pub(super) fn resize_handle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        div()
            .id(RESIZE_HANDLE_ID)
            .debug_selector(|| RESIZE_HANDLE_ID.to_string())
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .bottom(px(0.0))
            .w(px(5.0))
            .occlude()
            .cursor(gpui_kit::CursorStyle::ResizeLeftRight)
            .hover(move |handle| handle.bg(hsla(colors.ring, 0.5)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_resize))
    }

    fn start_resize(
        &mut self,
        event: &gpui_kit::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = self
            .active_tab_id
            .as_deref()
            .and_then(|tab_id| self.controller.with_state(tab_id, |state| state.width))
            .unwrap_or(DEFAULT_SFTP_DRAWER_WIDTH);
        self.resizing = Some(ResizeDrag {
            start_x: f32::from(event.position.x),
            start_width: width,
        });
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    /// Applies one move of the resize drag. The drawer sits on the right, so
    /// moving the pointer left widens it.
    fn drag_resize(&mut self, position_x: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.resizing else {
            return;
        };
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let width = drag.start_width + (drag.start_x - position_x);
        self.controller.set_width(&tab_id, width);
        cx.notify();
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        if self.resizing.take().is_some() {
            cx.notify();
        }
    }

    /// Keeps a drag alive beyond the 5 px handle by listening on the window.
    pub(super) fn resize_tracker(&self, cx: &Context<Self>) -> impl IntoElement {
        let view = cx.entity().downgrade();
        let release = view.clone();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != gpui_kit::DispatchPhase::Capture {
                        return;
                    }
                    let position_x = f32::from(event.position.x);
                    let _ = view.update(cx, |view, cx| {
                        if view.resizing.is_some() {
                            view.drag_resize(position_x, cx);
                            cx.stop_propagation();
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == gpui_kit::DispatchPhase::Capture
                        && event.button == MouseButton::Left
                    {
                        let _ = release.update(cx, |view, cx| view.finish_resize(cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}
