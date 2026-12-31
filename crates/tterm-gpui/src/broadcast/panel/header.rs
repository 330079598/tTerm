//! The modal's header, mode switch and target action bar.

use gpui_kit::prelude::*;
use gpui_kit::{Context, CursorStyle, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{REFRESH_CW, X};
use tterm_ui::tokens::gpui::hsla;

use super::super::BroadcastManagerView;
use super::super::layout::{CONTROL_RADIUS, MODE_TAB_RADIUS};
use super::super::store::BroadcastMode;
use super::{
    BROADCAST_CLEAR_ID, BROADCAST_CLOSE_ID, BROADCAST_HEADER_COUNT_ID, BROADCAST_HEADER_ID,
    BROADCAST_HEADER_TITLE_ID, BROADCAST_LIVE_LABEL_ID, BROADCAST_MODE_COMMAND_ID,
    BROADCAST_MODE_LIVE_ID, BROADCAST_RECONNECT_ID, BROADCAST_SELECT_ALL_ID,
    BROADCAST_SELECT_VISIBLE_ID,
};

impl BroadcastManagerView {
    /// The title, the selected count, the LIVE label and the close button.
    pub(super) fn panel_header(&self, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let selected = self.store.selected_count();
        let title = self.text(cx, keys::broadcast::TITLE);
        let count = self.text_count(cx, keys::broadcast::SELECTED, selected);
        let mut right = div().flex().flex_none().items_center().gap(px(6.0));
        if self.store.is_live_running() {
            right = right.child(
                div()
                    .id(BROADCAST_LIVE_LABEL_ID)
                    .debug_selector(|| BROADCAST_LIVE_LABEL_ID.to_string())
                    .text_size(px(10.0))
                    .line_height(px(13.0))
                    .font_weight(FontWeight(800.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text(cx, keys::broadcast::LIVE_BADGE)),
            );
        }
        let close_label = self.text(cx, keys::broadcast::CLOSE);
        right = right.child(
            div()
                .id(BROADCAST_CLOSE_ID)
                .debug_selector(|| BROADCAST_CLOSE_ID.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(CONTROL_RADIUS))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(close_label)
                .hover(move |style| style.bg(hsla(colors.muted, 0.7)))
                .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)))
                .action_icon(X, hsla(colors.muted_foreground, 1.0), 14.0),
        );
        div()
            .id(BROADCAST_HEADER_ID)
            .debug_selector(|| BROADCAST_HEADER_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .mb(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .child(
                        div()
                            .id(BROADCAST_HEADER_TITLE_ID)
                            .debug_selector(|| BROADCAST_HEADER_TITLE_ID.to_string())
                            .flex_none()
                            .text_size(px(16.0))
                            .line_height(px(21.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .id(BROADCAST_HEADER_COUNT_ID)
                            .debug_selector(|| BROADCAST_HEADER_COUNT_ID.to_string())
                            .flex_none()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(count),
                    ),
            )
            .child(right)
    }

    /// The command and live mode tabs, which a running broadcast holds.
    pub(super) fn mode_tabs(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let disabled = self.store.is_live_running() || self.store.is_preparing();
        div()
            .flex_none()
            .flex()
            .items_center()
            .w_full()
            .p(px(3.0))
            .mb(px(10.0))
            .rounded(px(CONTROL_RADIUS))
            .bg(hsla(colors.muted, 0.65))
            .child(self.mode_tab(
                BROADCAST_MODE_COMMAND_ID,
                keys::broadcast::COMMAND_MODE,
                BroadcastMode::Command,
                disabled,
                cx,
            ))
            .child(self.mode_tab(
                BROADCAST_MODE_LIVE_ID,
                keys::broadcast::LIVE_MODE,
                BroadcastMode::Live,
                disabled,
                cx,
            ))
    }

    /// One mode tab, filled while it is the current mode.
    fn mode_tab(
        &self,
        id: &'static str,
        key: TranslationKey,
        mode: BroadcastMode,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, key);
        let active = self.store.mode() == mode;
        let foreground = if active && mode == BroadcastMode::Live {
            colors.destructive
        } else if active {
            colors.foreground
        } else {
            colors.muted_foreground
        };
        let tab = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .justify_center()
            .py(px(6.0))
            .px(px(8.0))
            .rounded(px(MODE_TAB_RADIUS))
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(active)
            .text_size(px(13.0))
            .line_height(px(17.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(foreground, 1.0))
            .when(active, |this| this.bg(hsla(colors.background, 1.0)))
            .opacity(if disabled { 0.5 } else { 1.0 })
            .cursor(if disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::PointingHand
            });
        if disabled {
            return tab.child(label);
        }
        tab.on_click(cx.listener(move |this, _, _, cx| {
            if this.store.set_mode(mode) {
                this.primary_open = false;
                cx.notify();
            }
        }))
        .child(label)
    }

    /// Select visible, Select all, Clear and Reconnect.
    pub(super) fn target_actions(&self, cx: &Context<Self>) -> Div {
        let preparing = self.store.is_preparing();
        let tab_count = self.store.tabs().len();
        let selected = self.store.selected_tab_ids().len();
        let (reconnect_key, reconnect_count) = if selected == 0 {
            (keys::broadcast::RECONNECT_ALL, tab_count)
        } else {
            (keys::broadcast::RECONNECT_SELECTED, selected)
        };
        let reconnect = self.text_count(cx, reconnect_key, reconnect_count);
        let reconnect_disabled = preparing || tab_count == 0;
        let actions = div()
            .flex_none()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(10.0))
            .mb(px(8.0))
            .child(self.action_button(
                BROADCAST_SELECT_VISIBLE_ID,
                keys::broadcast::SELECT_VISIBLE,
                preparing,
                cx,
            ))
            .child(self.action_button(
                BROADCAST_SELECT_ALL_ID,
                keys::broadcast::SELECT_ALL,
                preparing,
                cx,
            ))
            .child(self.action_button(BROADCAST_CLEAR_ID, keys::broadcast::CLEAR, preparing, cx));
        let reconnect = self.action_shell(
            BROADCAST_RECONNECT_ID,
            reconnect,
            Some(REFRESH_CW),
            reconnect_disabled,
            true,
        );
        let reconnect = if reconnect_disabled {
            reconnect
        } else {
            reconnect.on_click(cx.listener(|this, _, window, cx| {
                this.request_reconnect(window, cx);
            }))
        };
        actions.child(reconnect)
    }

    /// One target action: a label-only button that runs one store change.
    fn action_button(
        &self,
        id: &'static str,
        key: TranslationKey,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, key);
        let button = self.action_shell(id, label.clone(), None, disabled, false);
        if disabled {
            return button;
        }
        match id {
            BROADCAST_SELECT_VISIBLE_ID => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.select_visible();
                cx.notify();
            })),
            BROADCAST_SELECT_ALL_ID => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.select_all();
                cx.notify();
            })),
            _ => button.on_click(cx.listener(|this, _, _, cx| {
                this.store.clear();
                this.publish_live_state(cx);
                cx.notify();
            })),
        }
    }

    /// The shared shell of one target action, with the reconnect button's
    /// border and right alignment when `reconnect` is set.
    fn action_shell(
        &self,
        id: &'static str,
        label: String,
        leading: Option<&'static [u8]>,
        disabled: bool,
        reconnect: bool,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let foreground = colors.muted_foreground;
        let mut shell = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(5.0))
            .min_h(px(28.0))
            .px(px(if reconnect { 8.0 } else { 0.0 }))
            .py(px(if reconnect { 4.0 } else { 2.0 }))
            .rounded(px(if reconnect { CONTROL_RADIUS } else { 0.0 }))
            .role(Role::Button)
            .aria_label(label.clone())
            .text_size(px(12.0))
            .line_height(px(17.0))
            .font_weight(FontWeight(if reconnect { 500.0 } else { 400.0 }))
            .text_color(hsla(foreground, 1.0))
            .opacity(if disabled { 0.45 } else { 1.0 })
            .cursor(if disabled {
                CursorStyle::OperationNotAllowed
            } else {
                CursorStyle::PointingHand
            });
        if reconnect {
            shell = shell
                .ml_auto()
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0));
        }
        if !disabled {
            let hover_color = hsla(colors.foreground, 1.0);
            shell = shell.hover(move |style| style.text_color(hover_color));
        }
        if let Some(leading) = leading {
            shell =
                shell.action_icon_if(!disabled, leading, hsla(colors.muted_foreground, 1.0), 12.0);
        }
        shell.child(label)
    }
}
