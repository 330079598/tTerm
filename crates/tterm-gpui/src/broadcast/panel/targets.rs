//! The target list: one row per tab, with its last write state.

use gpui_kit::prelude::*;
use gpui_kit::{Context, CursorStyle, Div, FontWeight, Role, Stateful, TextAlign, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{CHECK, KEYBOARD, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::super::BroadcastManagerView;
use super::super::store::{BroadcastConnectionState, BroadcastMode, BroadcastTabInfo};
use super::{BROADCAST_EMPTY_ID, BROADCAST_TARGET_LIST_ID, BROADCAST_TARGET_PREFIX};

impl BroadcastManagerView {
    /// Every listed tab with its last write, between the list's two borders.
    pub(super) fn target_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let mut list = div()
            .id(BROADCAST_TARGET_LIST_ID)
            .debug_selector(|| BROADCAST_TARGET_LIST_ID.to_string())
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .border_t(px(1.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .role(Role::ListBox);
        if self.store.tabs().is_empty() {
            list = list.child(
                div()
                    .id(BROADCAST_EMPTY_ID)
                    .debug_selector(|| BROADCAST_EMPTY_ID.to_string())
                    .flex_none()
                    .w_full()
                    .px(px(8.0))
                    .py(px(24.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .text_align(TextAlign::Center)
                    .child(self.text(cx, keys::broadcast::NO_TERMINALS)),
            );
        } else {
            for tab in self.store.tabs() {
                list = list.child(self.target_row(tab, cx));
            }
        }
        ScrollContainer::with_vertical_scrollbar("broadcast-target-list-scroll", list)
    }

    /// One target row: its checkbox, title, kind and last write.
    fn target_row(&self, tab: &BroadcastTabInfo, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let preparing = self.store.is_preparing();
        let primary = self.store.mode() == BroadcastMode::Live
            && self.store.effective_primary_input_tab_id() == Some(tab.tab_id.as_str());
        let selected = !primary && self.store.selected_tab_ids().contains(&tab.tab_id);
        let (status, writable) = self.status_label(tab, cx);
        let kind_label = if tab.is_ssh {
            "SSH".to_owned()
        } else {
            self.text(cx, keys::broadcast::LOCAL).to_uppercase()
        };
        let selector = format!("{BROADCAST_TARGET_PREFIX}{}", tab.tab_id);
        let tab_id = tab.tab_id.clone();
        let checkbox = self.target_checkbox(selected, primary || preparing);
        let mut row = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(38.0))
            .role(Role::ListItem)
            .aria_selected(selected)
            .when(primary, |this| {
                this.bg(hsla(colors.primary, 0.06))
                    .cursor(CursorStyle::OperationNotAllowed)
            })
            .when(!primary && preparing, |this| {
                this.cursor(CursorStyle::OperationNotAllowed)
            })
            .when(!primary && !preparing, |this| this.cursor_pointer())
            .child(checkbox)
            .child(
                div()
                    .flex_1()
                    .min_w(px(80.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(tab.title.clone()),
            );
        if primary {
            row = row.child(self.primary_badge(cx));
        } else {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(kind_label),
            );
        }
        row = row.child(
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(
                    if writable {
                        colors.success
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ))
                .child(status),
        );
        if primary || preparing {
            return row;
        }
        row.on_click(cx.listener(move |this, _, _, cx| {
            this.store.toggle_target(&tab_id);
            cx.notify();
        }))
    }

    /// The fourteen-pixel checkbox of one target row.
    fn target_checkbox(&self, selected: bool, disabled: bool) -> Div {
        let colors = self.theme.colors;
        let checkbox = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(14.0))
            .rounded(px(3.0))
            .border(px(1.0))
            .border_color(hsla(
                if selected {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .opacity(if disabled { 0.55 } else { 1.0 })
            .when(selected, |this| this.bg(hsla(colors.primary, 1.0)));
        if selected {
            checkbox.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0))
        } else {
            checkbox
        }
    }

    /// The `Primary input` badge of the live source.
    fn primary_badge(&self, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .whitespace_nowrap()
            .text_size(px(11.0))
            .line_height(px(15.0))
            .font_weight(FontWeight(650.0))
            .text_color(hsla(colors.primary, 1.0))
            .child(icon(KEYBOARD, hsla(colors.primary, 1.0), 11.0))
            .child(self.text(cx, keys::broadcast::PRIMARY_INPUT))
    }

    /// What the last write or the connection says about one target.
    fn status_label(&self, tab: &BroadcastTabInfo, cx: &Context<Self>) -> (String, bool) {
        let writable = tab.connection_state == BroadcastConnectionState::Connected
            && !self.store.is_unavailable(&tab.tab_id);
        if let Some(result) = self.store.latest_result(&tab.tab_id) {
            return (
                self.text(cx, keys::broadcast::write_status_key(result.status.clone())),
                writable,
            );
        }
        let key = if writable {
            keys::broadcast::CONNECTED
        } else {
            match tab.connection_state {
                BroadcastConnectionState::Connecting => keys::broadcast::CONNECTING,
                BroadcastConnectionState::Reconnecting => keys::broadcast::STATUS_RECONNECTING,
                BroadcastConnectionState::Connected | BroadcastConnectionState::Disconnected => {
                    keys::broadcast::UNAVAILABLE
                }
            }
        };
        (self.text(cx, key), writable)
    }
}
