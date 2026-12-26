//! The delete confirmation dialog.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, KeyDownEvent, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::theme::Theme;

use super::ProxySetting;
use super::dialog::{ConfirmParts, confirm_modal};
use super::{DELETE_CANCEL_ID, DELETE_CONFIRM_ID, DELETE_DIALOG_ID, DELETE_TRAP_ID};

pub(super) fn render(page: &mut ProxySetting, cx: &mut Context<ProxySetting>) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let title = page.text(cx, keys::proxies::DELETE_TITLE);
    let description = page.delete_message(cx).unwrap_or_default();
    let close_label = page.text(cx, keys::COMMON_CLOSE);
    let footer = footer(page, theme, cx);
    let focus = page.focus.clone();
    confirm_modal(
        theme,
        ConfirmParts {
            id: DELETE_DIALOG_ID,
            trap_id: DELETE_TRAP_ID,
            title,
            description,
            footer,
            focus: &focus,
        },
        close_label,
        cx,
        ProxySetting::delete_key,
        close_delete,
    )
}

/// Dismisses the delete confirmation unless its write is already running.
fn close_delete(page: &mut ProxySetting, _window: &mut Window, cx: &mut Context<ProxySetting>) {
    if page.state.deleting_id.is_none() {
        page.cancel_delete(cx);
    }
}

impl ProxySetting {
    /// Escape keeps the proxy, Enter deletes it.
    fn delete_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_delete(cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm_delete(cx);
            }
            _ => {}
        }
    }
}

fn footer(page: &ProxySetting, theme: Theme, cx: &mut Context<ProxySetting>) -> Div {
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let confirm = page.text(cx, keys::COMMON_DELETE);
    let cancel_button = button(
        DELETE_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| DELETE_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel)
    .on_click(cx.listener(|this, _, _, cx| this.cancel_delete(cx)));
    let confirm_button = button(
        DELETE_CONFIRM_ID,
        confirm.clone(),
        Variant::Destructive,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| DELETE_CONFIRM_ID.to_string())
    .role(Role::Button)
    .aria_label(confirm)
    .on_click(cx.listener(|this, _, _, cx| this.confirm_delete(cx)));
    div()
        .flex()
        .gap(px(8.0))
        .child(cancel_button)
        .child(confirm_button)
}
