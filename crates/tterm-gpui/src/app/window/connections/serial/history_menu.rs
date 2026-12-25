//! The send bar's history menu.
//!
//! It mirrors `SerialSendHistoryMenu.tsx`: each recorded send with the mode it
//! went out in, the action that puts it back in the draft, a delete on every
//! row, and a clear that asks once before it forgets everything.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, Role, SharedString, Stateful, TestSupportExt as _,
    Window, div, px, svg,
};
use tterm_core::i18n::keys;
use tterm_core::serial::history::SerialSendMode;
use tterm_ui::components::icons::TRASH_2;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::actions::SerialRequest;
use super::{
    SEND_HISTORY_CANCEL_ID, SEND_HISTORY_CLEAR_ID, SEND_HISTORY_CLEAR_QUESTION_ID,
    SEND_HISTORY_CONFIRM_ID, SEND_HISTORY_DELETE_ID, SEND_HISTORY_EMPTY_ID, SEND_HISTORY_MENU_ID,
    SEND_HISTORY_ROW_ID, SerialTabBar,
};

/// The menu's width, as wide as a narrow pane allows.
const MENU_WIDTH: f32 = 320.0;
/// The tallest the list grows before it scrolls.
const MENU_MAX_HEIGHT: f32 = 220.0;
/// One row's height.
const ROW_HEIGHT: f32 = 24.0;

impl SerialTabBar {
    /// The dropdown under the history toggle.
    pub(super) fn render_history_menu(&self, cx: &mut Context<Self>) -> ScrollContainer {
        let colors = self.theme.colors;
        let mut menu = div()
            .id(SEND_HISTORY_MENU_ID)
            .debug_selector(|| SEND_HISTORY_MENU_ID.to_string())
            .mx(px(8.0))
            .mb(px(4.0))
            .w(px(MENU_WIDTH))
            .max_h(px(MENU_MAX_HEIGHT))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(4.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .role(Role::Menu);
        if self.state.history.is_empty() {
            let label: SharedString = self.text(cx, keys::serial::SEND_HISTORY_EMPTY).into();
            let menu = menu.child(
                div()
                    .id(SEND_HISTORY_EMPTY_ID)
                    .debug_selector(|| SEND_HISTORY_EMPTY_ID.to_string())
                    .aria_label(label.clone())
                    .px(px(6.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(label),
            );
            return ScrollContainer::with_vertical_scrollbar(SEND_HISTORY_MENU_ID, menu);
        }
        for index in 0..self.state.history.len() {
            menu = menu.child(self.render_history_row(index, cx));
        }
        let menu = menu.child(self.render_history_footer(cx));
        ScrollContainer::with_vertical_scrollbar(SEND_HISTORY_MENU_ID, menu)
    }

    /// One send: its mode, its text and the action that forgets it.
    fn render_history_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let Some(send) = self.state.history.get(index) else {
            return div().into_any_element();
        };
        let mode: SharedString = match send.mode {
            SerialSendMode::Hex => "HEX".to_string(),
            SerialSendMode::Text => self.text(cx, keys::serial::SEND_TEXT),
        }
        .into();
        let text: SharedString = send.text.clone().into();
        let selector = format!("{SEND_HISTORY_ROW_ID}-{index}");
        let delete_selector = format!("{SEND_HISTORY_DELETE_ID}-{index}");
        let delete_label: SharedString = self.text(cx, keys::serial::SEND_HISTORY_DELETE).into();
        let delete_tooltip = delete_label.clone();
        div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .role(Role::MenuItem)
            .aria_label(text.clone())
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(ROW_HEIGHT))
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(move |row| row.bg(hsla(colors.muted, 1.0)))
            .child(
                div()
                    .flex_none()
                    .w(px(28.0))
                    .text_size(px(9.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(mode),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(11.0))
                    .child(text),
            )
            .child(
                div()
                    .id(delete_selector.clone())
                    .debug_selector(move || delete_selector.clone())
                    .role(Role::Button)
                    .aria_label(delete_label)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(18.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(move |action| action.bg(hsla(colors.muted, 1.0)))
                    .tooltip(move |window, cx| {
                        Tooltip::new(delete_tooltip.clone()).build(window, cx)
                    })
                    .child(
                        svg()
                            .data(TRASH_2)
                            .size(px(12.0))
                            .text_color(hsla(colors.muted_foreground, 1.0)),
                    )
                    .on_click(cx.listener(move |bar, _, _, cx| {
                        // Deleting one send must not also pick the row it
                        // sits in, which would close the menu.
                        cx.stop_propagation();
                        bar.delete_send(index, cx);
                    })),
            )
            .on_click(cx.listener(move |bar, _, window, cx| bar.pick_send(index, window, cx)))
            .test_support()
            .into_any_element()
    }

    /// The clear action, or the confirmation that replaces it.
    fn render_history_footer(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let footer = div()
            .mt(px(4.0))
            .pt(px(4.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        if self.state.confirming_clear {
            let question: SharedString = self
                .text(cx, keys::serial::SEND_HISTORY_CLEAR_CONFIRM)
                .into();
            let cancel = self
                .footer_action(
                    SEND_HISTORY_CANCEL_ID,
                    self.text(cx, keys::COMMON_CANCEL),
                    false,
                )
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.state.confirming_clear = false;
                    cx.notify();
                }));
            let confirm = self
                .footer_action(
                    SEND_HISTORY_CONFIRM_ID,
                    self.text(cx, keys::serial::SEND_HISTORY_CLEAR),
                    true,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.clear_sends(cx)));
            return footer
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .id(SEND_HISTORY_CLEAR_QUESTION_ID)
                        .debug_selector(|| SEND_HISTORY_CLEAR_QUESTION_ID.to_string())
                        .aria_label(question.clone())
                        .px(px(4.0))
                        .text_size(px(10.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(question)
                        .test_support(),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(4.0))
                        .child(cancel)
                        .child(confirm),
                );
        }
        let label: SharedString = self.text(cx, keys::serial::SEND_HISTORY_CLEAR).into();
        footer.child(
            div()
                .id(SEND_HISTORY_CLEAR_ID)
                .debug_selector(|| SEND_HISTORY_CLEAR_ID.to_string())
                .role(Role::Button)
                .aria_label(label.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(ROW_HEIGHT))
                .px(px(4.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .text_size(px(11.0))
                .text_color(hsla(colors.destructive, 1.0))
                .hover(move |action| action.bg(hsla(colors.muted, 1.0)))
                .child(
                    svg()
                        .data(TRASH_2)
                        .size(px(12.0))
                        .text_color(hsla(colors.destructive, 1.0)),
                )
                .child(label)
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.state.confirming_clear = true;
                    cx.notify();
                })),
        )
    }

    /// One confirmation action.
    fn footer_action(&self, id: &'static str, label: String, destructive: bool) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = label.into();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(20.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .when(destructive, move |action| {
                action
                    .bg(hsla(colors.destructive, 1.0))
                    .text_color(hsla(colors.destructive_foreground, 1.0))
            })
            .when(!destructive, move |action| {
                action
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .hover(move |action| action.bg(hsla(colors.muted, 1.0)))
            })
            .child(label)
    }

    /// Puts one recorded send back in the draft and closes the menu.
    fn pick_send(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.recall(Some(index), window, cx);
        self.state.history_menu_open = false;
        self.state.confirming_clear = false;
        cx.notify();
    }

    /// Forgets one recorded send.
    fn delete_send(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(send) = self.state.history.get(index).cloned() else {
            return;
        };
        self.state.history_index = None;
        self.run_history(
            SerialRequest::DeleteSend {
                connection_key: self.connection_key.clone(),
                id: send.id,
            },
            cx,
        );
    }

    /// Forgets everything the connection's send bar sent.
    fn clear_sends(&mut self, cx: &mut Context<Self>) {
        self.state.history_index = None;
        self.state.confirming_clear = false;
        self.state.history_menu_open = false;
        self.run_history(
            SerialRequest::ClearSends {
                connection_key: self.connection_key.clone(),
            },
            cx,
        );
    }
}
