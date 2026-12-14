//! The delete and reset-traffic confirmation dialogs.
//!
//! Both name the rule they change in the description, so a mis-click cannot
//! delete the wrong tunnel, and both put the destructive choice on the right.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, KeyDownEvent, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use super::modal::{ConfirmModal, confirm_modal};
use super::view::TunnelPageView;

pub(crate) const CONFIRM_DIALOG_ID: &str = "tunnel-confirm-dialog";
pub(crate) const CONFIRM_TRAP_ID: &str = "tunnel-confirm-focus-trap";
pub(crate) const CONFIRM_CANCEL_ID: &str = "tunnel-confirm-cancel";
pub(crate) const CONFIRM_ACCEPT_ID: &str = "tunnel-confirm-accept";

pub(super) fn render(page: &TunnelPageView, cx: &mut Context<TunnelPageView>) -> AnyElement {
    let theme = page.theme;
    let Some(state) = page.confirm.as_ref() else {
        return div().into_any_element();
    };
    let deleting = state.action.is_delete();
    let title = page.text(
        cx,
        if deleting {
            keys::tunnels::DELETE_CONFIRM_TITLE
        } else {
            keys::tunnels::STATS_RESET_CONFIRM_TITLE
        },
    );
    let description = page.text_arg(
        cx,
        if deleting {
            keys::tunnels::DELETE_CONFIRM_DESCRIPTION
        } else {
            keys::tunnels::STATS_RESET_CONFIRM_DESCRIPTION
        },
        "name",
        state.action.rule().name.as_str(),
    );
    let footer = footer(page, deleting, cx);
    let state = page.confirm.as_ref();
    let busy = state.is_some_and(|state| state.busy);
    let close_label = page.text(cx, keys::COMMON_CLOSE);
    let focus = page.focus.clone();
    confirm_modal(
        theme,
        ConfirmModal {
            id: CONFIRM_DIALOG_ID,
            trap_id: CONFIRM_TRAP_ID,
            title,
            description,
            body: None,
            footer,
            focus: &focus,
            destructive: true,
            close_label,
            busy,
        },
        cx,
        TunnelPageView::confirm_key,
        TunnelPageView::cancel_confirm,
    )
}

impl TunnelPageView {
    /// Escape keeps the rule, Enter performs the write.
    fn confirm_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm.as_ref().is_some_and(|state| state.busy) {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_confirm(cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_action(window, cx);
            }
            _ => {}
        }
    }
}

fn footer(page: &TunnelPageView, deleting: bool, cx: &mut Context<TunnelPageView>) -> Div {
    let theme = page.theme;
    let busy = page.confirm.as_ref().is_some_and(|state| state.busy);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let accept = page.text(
        cx,
        if deleting {
            keys::COMMON_DELETE
        } else {
            keys::tunnels::STATS_RESET
        },
    );
    let mut cancel_button = button(
        CONFIRM_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Default,
        ButtonState {
            disabled: busy,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| CONFIRM_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel);
    if !busy {
        cancel_button =
            cancel_button.on_click(cx.listener(|this, _, _, cx| this.cancel_confirm(cx)));
    }
    let mut accept_button = button(
        CONFIRM_ACCEPT_ID,
        accept.clone(),
        Variant::Destructive,
        ButtonSize::Default,
        ButtonState {
            disabled: busy,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| CONFIRM_ACCEPT_ID.to_string())
    .role(Role::Button)
    .aria_label(accept);
    if !busy {
        accept_button = accept_button
            .on_click(cx.listener(|this, _, window, cx| this.confirm_action(window, cx)));
    }
    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(cancel_button)
        .child(accept_button)
}
