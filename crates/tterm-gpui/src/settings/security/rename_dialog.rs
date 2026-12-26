//! The rename-key dialog, over the one key whose name is being changed.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, KeyDownEvent, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::Variant;

use super::dialogs::{ModalParts, dialog_button, modal};
use super::view_common::{alert, field, text_input};
use super::{
    RENAME_CANCEL_ID, RENAME_DIALOG_ID, RENAME_ERROR_ID, RENAME_NAME_ID, RENAME_SUBMIT_ID,
    RENAME_TRAP_ID, SecuritySetting,
};

/// The rename-key dialog over the key whose name is being changed.
pub(super) fn render(
    page: &mut SecuritySetting,
    _window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let Some(draft) = page.state.rename_key.clone() else {
        return div().into_any_element();
    };
    let title = page.text(cx, keys::security::KEYS_RENAME);
    let name_label = page.text(cx, keys::security::IMPORT_KEY_NAME);
    let submitting = draft.submitting;
    let mut body = div().flex().flex_col().gap(px(10.0));
    if let Some(input) = page.input(|inputs| &inputs.rename_name) {
        body = body.child(field(
            theme,
            name_label,
            text_input(theme, RENAME_NAME_ID, &input, submitting).into_any_element(),
        ));
    }
    if let Some(error) = draft.error.clone() {
        body = body.child(alert(theme, RENAME_ERROR_ID, &error));
    }
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let submit = page.text(cx, keys::security::KEYS_RENAME);
    let cancel_button = dialog_button(
        theme,
        RENAME_CANCEL_ID,
        cancel,
        Variant::Outline,
        submitting,
    );
    let submit_button = dialog_button(
        theme,
        RENAME_SUBMIT_ID,
        submit,
        Variant::Default,
        submitting,
    );
    let mut footer = div().flex().gap(px(6.0));
    if !submitting {
        footer = footer
            .child(cancel_button.on_click(cx.listener(|this, _, window, cx| {
                this.close_rename_key(window, cx);
            })))
            .child(
                submit_button.on_click(cx.listener(|this, _, _, cx| this.submit_typed_rename(cx))),
            );
    } else {
        footer = footer.child(cancel_button).child(submit_button);
    }
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: RENAME_DIALOG_ID,
            trap_id: RENAME_TRAP_ID,
            title,
            description: draft.original_name,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        SecuritySetting::rename_key,
    )
}

impl SecuritySetting {
    /// Escape closes the rename dialog, Enter renames the key.
    fn rename_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .state
            .rename_key
            .as_ref()
            .is_some_and(|draft| draft.submitting)
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_rename_key(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_typed_rename(cx);
            }
            _ => {}
        }
    }
}
