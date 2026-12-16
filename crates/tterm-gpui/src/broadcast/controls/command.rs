//! The command mode's multiline editor and Send button.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::{Sizable, Size};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, CursorStyle, DispatchPhase, Div, Entity, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Stateful, Window, canvas, div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{SEND, icon};
use tterm_ui::tokens::gpui::hsla;

use super::super::layout::{CONTROL_RADIUS, PANEL_BORDER_WIDTH, PanelLayout, panel_layout};
use super::super::store::is_multiline;
use super::super::{BroadcastManagerView, COMMAND_FIELD_MIN_HEIGHT};
use super::action::{ActionTone, panel_button};
use super::{BROADCAST_COMMAND_INPUT_ID, BROADCAST_COMMAND_RESIZE_ID, BROADCAST_SEND_ID};

/// The stylesheet's textarea padding on every side.
const COMMAND_FIELD_PADDING: f32 = 8.0;
/// The header, mode switch and target actions above the list.
const FIXED_TOP_HEIGHT: f32 = 36.0 + 45.0 + 36.0;
/// The command editor's top padding, gap and Send button below the field.
const COMMAND_CHROME_HEIGHT: f32 = 10.0 + 8.0 + 29.0;
/// One target row and the list's borders kept visible above the editor.
const RESERVED_LIST_HEIGHT: f32 = 40.0;
/// The diagonal grip drawn in the resize handle's corner.
const RESIZE_GRIP: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"><path d="M21 9 9 21M21 15l-6 6"/></svg>"#;

/// The panel layout for the current window size.
fn layout_for_window(window: &Window) -> PanelLayout {
    let viewport = window.viewport_size();
    panel_layout(f32::from(viewport.width), f32::from(viewport.height))
}

/// The tallest command field that still leaves Send and part of the list on screen.
fn command_field_max_height(layout: PanelLayout) -> f32 {
    let inner = (layout.height - layout.padding * 2.0 - PANEL_BORDER_WIDTH * 2.0).max(0.0);
    (inner - FIXED_TOP_HEIGHT - COMMAND_CHROME_HEIGHT - RESERVED_LIST_HEIGHT)
        .max(COMMAND_FIELD_MIN_HEIGHT)
}

impl BroadcastManagerView {
    /// The multiline command field and its Send button.
    pub(crate) fn command_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let field_height = self.command_field_height(layout_for_window(window));
        let placeholder = self.text(cx, keys::broadcast::COMMAND_PLACEHOLDER);
        let input = self.ensure_command_input(window, &placeholder, cx);
        let disabled = self.store.is_preparing();
        let count = self.store.selected_tab_ids().len();
        let label = if disabled {
            self.text(cx, keys::broadcast::WAITING_FOR_CONNECTIONS)
        } else {
            self.text_count(cx, keys::broadcast::SEND, count)
        };
        let empty = input.read(cx).value().trim().is_empty();
        let send_disabled = count == 0 || disabled || empty;
        let mut send = panel_button(
            self.theme,
            BROADCAST_SEND_ID,
            label,
            SEND,
            14.0,
            ActionTone::Primary,
            send_disabled,
        )
        .self_end();
        if !send_disabled {
            send =
                send.on_click(cx.listener(|this, _, window, cx| this.submit_command(window, cx)));
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_stretch()
            .gap(px(8.0))
            .pt(px(10.0))
            .child(self.command_field(&input, disabled, field_height, cx))
            .child(send)
    }

    /// The themed frame around the multiline field.
    fn command_field(
        &self,
        input: &Entity<TextareaState>,
        disabled: bool,
        height: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let font = self.font_family.clone();
        let field_font = font.clone();
        // The component injects its own `Size` padding into the multiline
        // editor even when the element padding is zero. `Size::Small` already
        // provides the stylesheet's 8 px horizontally; the frame supplies the
        // rest on each axis so the text sits 8 px from every edge.
        let editor_px = Size::Small.input_px();
        let editor_py = Size::Small.input_py();
        let frame_px = px((COMMAND_FIELD_PADDING - f32::from(editor_px)).max(0.0));
        let frame_py = px((COMMAND_FIELD_PADDING - f32::from(editor_py)).max(0.0));
        div()
            .id(BROADCAST_COMMAND_INPUT_ID)
            .debug_selector(|| BROADCAST_COMMAND_INPUT_ID.to_string())
            .relative()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // Enter sends and Shift+Enter keeps the newline. Capturing the
                // key before the editor sees it is what keeps a send from also
                // inserting a line, whatever the editor's own Enter mode is.
                if event.keystroke.key == "enter" && !event.keystroke.modifiers.shift {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.submit_command(window, cx);
                }
            }))
            .flex()
            .w_full()
            .h(px(height))
            .min_h(px(COMMAND_FIELD_MIN_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .px(frame_px)
            .py(frame_py)
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(hsla(colors.foreground, 1.0))
            .font_family(font)
            .child(
                Textarea::new(input)
                    .appearance(false)
                    .bordered(false)
                    .disabled(disabled)
                    .size_full()
                    .min_h_0()
                    .with_size(Size::Small)
                    .p(px(0.0))
                    .font_family(field_font)
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(hsla(colors.foreground, 1.0)),
            )
            .child(
                div()
                    .id(BROADCAST_COMMAND_RESIZE_ID)
                    .debug_selector(|| BROADCAST_COMMAND_RESIZE_ID.to_string())
                    .absolute()
                    .right(px(2.0))
                    .bottom(px(2.0))
                    .flex()
                    .items_end()
                    .justify_end()
                    .size(px(16.0))
                    .rounded(px(2.0))
                    .cursor(CursorStyle::ResizeUpDown)
                    .occlude()
                    .hover(move |style| style.bg(hsla(colors.muted, 0.8)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            let max_height = command_field_max_height(layout_for_window(window));
                            this.begin_command_resize(f32::from(event.position.y), max_height);
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                    )
                    .child(icon(RESIZE_GRIP, hsla(colors.muted_foreground, 0.75), 12.0)),
            )
            .child(self.command_resize_tracker(cx))
    }

    /// The command field's displayed height, capped to the panel's remaining room.
    fn command_field_height(&self, layout: PanelLayout) -> f32 {
        self.command_height
            .clamp(COMMAND_FIELD_MIN_HEIGHT, command_field_max_height(layout))
    }

    /// Records the pointer and field height where a resize started.
    fn begin_command_resize(&mut self, pointer_y: f32, max_height: f32) {
        let height = self
            .command_height
            .clamp(COMMAND_FIELD_MIN_HEIGHT, max_height);
        self.command_height = height;
        self.command_resize_origin = Some((pointer_y, height));
    }

    /// Tracks the pointer during a resize drag, returning whether one is active.
    fn drag_command_resize(
        &mut self,
        pointer_y: f32,
        pressed: bool,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        if !pressed {
            return self.end_command_resize(cx);
        }
        let Some((start_y, start_height)) = self.command_resize_origin else {
            return false;
        };
        let height =
            (start_height + pointer_y - start_y).clamp(COMMAND_FIELD_MIN_HEIGHT, max_height);
        if (self.command_height - height).abs() > 0.01 {
            self.command_height = height;
            cx.notify();
        }
        true
    }

    /// Ends a resize drag, repainting the handle when one was in progress.
    fn end_command_resize(&mut self, cx: &mut Context<Self>) -> bool {
        if self.command_resize_origin.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Follows a resize drag across the window until the button is released.
    fn command_resize_tracker(&self, cx: &Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moving = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let max_height = command_field_max_height(layout_for_window(window));
                    let y = f32::from(event.position.y);
                    let pressed = event.pressed_button == Some(MouseButton::Left);
                    let active = moving
                        .update(cx, |view, cx| {
                            view.drag_command_resize(y, pressed, max_height, cx)
                        })
                        .unwrap_or(false);
                    if active {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
                let releasing = owner.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let ended = releasing
                        .update(cx, |view, cx| view.end_command_resize(cx))
                        .unwrap_or(false);
                    if ended {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// The command field, created and subscribed on first use.
    fn ensure_command_input(
        &mut self,
        window: &mut Window,
        placeholder: &str,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(input) = &self.command {
            return input.clone();
        }
        let placeholder = placeholder.to_owned();
        // The editor's own Enter mode is the fallback for a platform that
        // delivers the key without the capture below; both stop a sent line
        // from also inserting a newline.
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .placeholder(placeholder)
        });
        self.command = Some(input.clone());
        self.command_subscription =
            Some(
                cx.subscribe_in(&input, window, |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }),
            );
        input
    }

    /// Sends what the command field holds, after confirming a multiline one.
    pub(super) fn submit_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.command.clone() else {
            return;
        };
        let command = input.read(cx).value().to_string();
        if command.trim().is_empty() || self.store.is_preparing() {
            return;
        }
        if is_multiline(&command) {
            self.open_multiline_confirm(command, cx);
            return;
        }
        if self.dispatch_command(command, cx) {
            self.clear_command(window, cx);
        }
    }
}
