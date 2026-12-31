//! The source tab's control banner while a live broadcast runs.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{KEYBOARD, PAUSE, PLAY, SQUARE, icon};
use tterm_ui::tokens::gpui::hsla;

use super::super::BroadcastManagerView;
use super::super::store::LiveBroadcastState;
use super::{
    BROADCAST_CONTROLS_ID, BROADCAST_CONTROLS_STATUS_ID, BROADCAST_PAUSE_ID, BROADCAST_RESUME_ID,
    BROADCAST_STOP_ID,
};

/// The icon size the banner's buttons use.
const ICON_SIZE: f32 = 13.0;
const BUTTON_RADIUS: f32 = 4.0;

impl BroadcastManagerView {
    /// Stops forwarding keys in the source tab, which keeps the broadcast.
    pub(crate) fn pause_live(&mut self, cx: &mut Context<Self>) {
        if self.store.pause_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// Forwards the source tab's keys again.
    pub(crate) fn resume_live(&mut self, cx: &mut Context<Self>) {
        if self.store.resume_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// Drops the broadcast and returns the panel to command mode.
    pub(crate) fn stop_live(&mut self, cx: &mut Context<Self>) {
        if self.store.stop_live() {
            self.publish_live_state(cx);
            cx.notify();
        }
    }

    /// The banner for `tab_id`, or `None` while it is not the live source.
    pub(crate) fn controls_element(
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
    ) -> Stateful<Div> {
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
        .action_icon(icon_data, hsla(foreground, 1.0), ICON_SIZE)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(hsla(foreground, 1.0))
                .child(label),
        )
    }
}
