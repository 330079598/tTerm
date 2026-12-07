//! The controls that act on a broadcast.
//!
//! The banner above the source pane is the only surface that says which pane is
//! being broadcast from while its tab is on screen, so it repeats the state of
//! every write: active, paused, or stopped. The panel's bottom section lives
//! here too: the command field in command mode and the Start and Stop controls
//! in live mode.

use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, KeyDownEvent, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{KEYBOARD, PAUSE, PLAY, RADIO_TOWER, SEND, SQUARE, icon};
use tterm_ui::tokens::gpui::hsla;

use super::BroadcastConfirm;
use super::BroadcastManagerView;
use super::store::{LiveBroadcastState, is_multiline};

/// The banner above the source pane.
pub const BROADCAST_CONTROLS_ID: &str = "broadcast-controls";
/// The status line inside the banner, which announces the live state.
pub const BROADCAST_CONTROLS_STATUS_ID: &str = "broadcast-controls-status";
/// The banner's pause button.
pub const BROADCAST_PAUSE_ID: &str = "broadcast-pause";
/// The banner's resume button, which replaces pause while paused.
pub const BROADCAST_RESUME_ID: &str = "broadcast-resume";
/// The banner's stop button.
pub const BROADCAST_STOP_ID: &str = "broadcast-stop";

/// The icon size the banner's buttons use.
const ICON_SIZE: f32 = 13.0;
const BUTTON_RADIUS: f32 = 4.0;

impl BroadcastManagerView {
    /// Stops forwarding keys in the source tab, which keeps the broadcast.
    pub(super) fn pause_live(&mut self, cx: &mut Context<Self>) {
        if self.store.pause_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// Forwards the source tab's keys again.
    pub(super) fn resume_live(&mut self, cx: &mut Context<Self>) {
        if self.store.resume_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// Drops the broadcast and returns the panel to command mode.
    pub(super) fn stop_live(&mut self, cx: &mut Context<Self>) {
        if self.store.stop_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// The banner for `tab_id`, or `None` while it is not the live source.
    pub(super) fn controls_element(
        &self,
        tab_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.store.is_live_running() {
            return None;
        }
        let source = self.store.source()?;
        if source.tab_id != tab_id {
            return None;
        }
        let colors = self.theme.colors;
        let state = self.store.live_state();
        let paused = state == LiveBroadcastState::Paused;
        let status = self.text(
            cx,
            if paused {
                keys::broadcast::LIVE_PAUSED
            } else {
                keys::broadcast::LIVE_ACTIVE
            },
        );
        let status_label = div()
            .id(BROADCAST_CONTROLS_STATUS_ID)
            .debug_selector(|| BROADCAST_CONTROLS_STATUS_ID.to_string())
            .flex()
            .items_center()
            .gap(px(6.0))
            .role(Role::Status)
            .child(icon(KEYBOARD, hsla(colors.primary, 1.0), ICON_SIZE))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(self.text(cx, keys::broadcast::PRIMARY_INPUT)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child("·"),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(status),
            );
        let toggle = if paused {
            self.controls_button(
                BROADCAST_RESUME_ID,
                keys::broadcast::RESUME_LIVE,
                PLAY,
                Variant::Ghost,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.resume_live(cx)))
        } else {
            self.controls_button(
                BROADCAST_PAUSE_ID,
                keys::broadcast::PAUSE_LIVE,
                PAUSE,
                Variant::Ghost,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.pause_live(cx)))
        };
        let stop = self
            .controls_button(
                BROADCAST_STOP_ID,
                keys::broadcast::STOP_LIVE,
                SQUARE,
                Variant::Destructive,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.stop_live(cx)));
        Some(
            div()
                .id(BROADCAST_CONTROLS_ID)
                .debug_selector(|| BROADCAST_CONTROLS_ID.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .h(px(32.0))
                .px(px(12.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.muted, 0.6))
                .text_color(hsla(colors.foreground, 1.0))
                .child(status_label)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(toggle)
                        .child(stop),
                )
                .into_any_element(),
        )
    }

    /// One small banner button with its icon and label.
    fn controls_button(
        &self,
        id: &'static str,
        key: TranslationKey,
        icon_data: &'static [u8],
        variant: Variant,
        cx: &Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let label = self.text(cx, key);
        let colors = self.theme.colors;
        let foreground = if variant == Variant::Destructive {
            colors.destructive_foreground
        } else {
            colors.foreground
        };
        button(
            id,
            "",
            variant,
            ButtonSize::Xs,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .gap(px(6.0))
        .rounded(px(BUTTON_RADIUS))
        .child(icon(icon_data, hsla(foreground, 1.0), ICON_SIZE))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(hsla(foreground, 1.0))
                .child(label),
        )
    }
}

/// The multiline command field.
pub const BROADCAST_COMMAND_INPUT_ID: &str = "broadcast-command-input";
/// The Send to N button.
pub const BROADCAST_SEND_ID: &str = "broadcast-send";
/// The Start live broadcast button.
pub const BROADCAST_START_LIVE_ID: &str = "broadcast-start-live";
/// The Stop live broadcast button the panel shows while running.
pub const BROADCAST_STOP_LIVE_ID: &str = "broadcast-stop-live";

impl BroadcastManagerView {
    /// The multiline command field and its Send button.
    pub(super) fn command_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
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
        let mut send = button(
            BROADCAST_SEND_ID,
            "",
            Variant::Default,
            ButtonSize::Xs,
            ButtonState {
                disabled: send_disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| BROADCAST_SEND_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .w_full()
        .h(px(28.0))
        .gap(px(6.0))
        .child(icon(SEND, hsla(colors.primary_foreground, 1.0), 14.0))
        .child(div().text_size(px(12.0)).child(label));
        if !send_disabled {
            send =
                send.on_click(cx.listener(|this, _, window, cx| this.submit_command(window, cx)));
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(12.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .child(self.command_field(&input, cx))
            .child(send)
    }

    /// The themed frame around the multiline field.
    fn command_field(&self, input: &Entity<TextareaState>, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let font = self.font_family.clone();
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
            .h(px(64.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.input, 1.0))
            .bg(hsla(colors.input, 0.3))
            .p(px(8.0))
            .text_size(px(12.0))
            .text_color(hsla(colors.foreground, 1.0))
            .font_family(font)
            .child(
                Textarea::new(input)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .min_h_0(),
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

    /// The idle description with Start, or the running source with Stop.
    pub(super) fn live_controls(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let mut section = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(12.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 0.8));
        if self.store.is_live_running() {
            let source = self
                .store
                .source()
                .and_then(|source| self.store.tab(&source.tab_id))
                .map_or_else(String::new, |tab| tab.title.clone());
            let arguments = [("name", ArgumentValue::Text(&source))];
            let request =
                TranslationRequest::new(keys::broadcast::LIVE_SOURCE).arguments(&arguments);
            let label = self.text_with(cx, request);
            let stop = self.text(cx, keys::broadcast::STOP_LIVE);
            return section
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(label),
                )
                .child(
                    button(
                        BROADCAST_STOP_LIVE_ID,
                        "",
                        Variant::Destructive,
                        ButtonSize::Xs,
                        ButtonState::default(),
                        self.theme,
                    )
                    .debug_selector(|| BROADCAST_STOP_LIVE_ID.to_string())
                    .role(Role::Button)
                    .aria_label(stop.clone())
                    .w_full()
                    .h(px(28.0))
                    .gap(px(6.0))
                    .child(icon(SQUARE, hsla(colors.destructive_foreground, 1.0), 12.0))
                    .child(div().text_size(px(12.0)).child(stop))
                    .on_click(cx.listener(|this, _, _, cx| this.stop_live(cx))),
                );
        }
        let description = self.text(cx, keys::broadcast::LIVE_READY_DESCRIPTION);
        let label = self.text(cx, keys::broadcast::START_LIVE);
        let disabled = !self.store.can_start_live()
            || self.store.live_target_count() == 0
            || self.store.is_preparing();
        let start = button(
            BROADCAST_START_LIVE_ID,
            "",
            Variant::Default,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| BROADCAST_START_LIVE_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .w_full()
        .h(px(28.0))
        .gap(px(6.0))
        .child(icon(
            RADIO_TOWER,
            hsla(colors.primary_foreground, 1.0),
            12.0,
        ))
        .child(div().text_size(px(12.0)).child(label));
        section = section.child(
            div()
                .text_size(px(12.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        );
        if disabled {
            return section.child(start);
        }
        section.child(start.on_click(cx.listener(|this, _, _, cx| {
            this.confirm = Some(BroadcastConfirm::StartLive);
            cx.notify();
        })))
    }
}
