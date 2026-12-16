//! The command mode's multiline editor and Send button.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, KeyDownEvent, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::SEND;
use tterm_ui::tokens::gpui::hsla;

use super::super::BroadcastManagerView;
use super::super::layout::CONTROL_RADIUS;
use super::super::store::is_multiline;
use super::action::{ActionTone, panel_button};
use super::{BROADCAST_COMMAND_INPUT_ID, BROADCAST_SEND_ID};

/// The command field's height from the stylesheet's 72 px minimum.
const COMMAND_FIELD_HEIGHT: f32 = 72.0;

impl BroadcastManagerView {
    /// The multiline command field and its Send button.
    pub(crate) fn command_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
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
            .child(self.command_field(&input, disabled, cx))
            .child(send)
    }

    /// The themed frame around the multiline field.
    fn command_field(
        &self,
        input: &Entity<TextareaState>,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let font = self.font_family.clone();
        let field_font = font.clone();
        div()
            .id(BROADCAST_COMMAND_INPUT_ID)
            .debug_selector(|| BROADCAST_COMMAND_INPUT_ID.to_string())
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
            .h(px(COMMAND_FIELD_HEIGHT))
            .min_h(px(COMMAND_FIELD_HEIGHT))
            .rounded(px(CONTROL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .p(px(8.0))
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
                    .p(px(0.0))
                    .font_family(field_font)
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(hsla(colors.foreground, 1.0)),
            )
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
