//! The verification prompt that confirms the person at the keyboard before a
//! saved password is shown.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, KeyDownEvent, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::ssh::secret_store::verification::VerificationPurpose;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use super::dialogs::{ModalParts, modal};
use super::view_common::{alert, field, password_field};
use super::{
    SecuritySetting, VERIFY_CANCEL_ID, VERIFY_DIALOG_ID, VERIFY_ERROR_ID, VERIFY_PASSWORD_ID,
    VERIFY_SUBMIT_ID, VERIFY_TRAP_ID,
};

/// The line explaining what the verification protects: showing a saved
/// password, or letting saved passwords leave the app.
pub(super) fn description_key(purpose: VerificationPurpose) -> TranslationKey {
    if purpose == VerificationPurpose::Reveal {
        keys::security::VERIFY_REVEAL_DESCRIPTION
    } else {
        keys::USER_VERIFICATION_SENSITIVE_DESC
    }
}

/// The prompt that confirms the person at the keyboard before a saved
/// password is shown.
pub(super) fn render(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let Some(prompt) = page.state.verification.clone() else {
        return div().into_any_element();
    };
    let title = page.text(cx, keys::USER_VERIFICATION_TITLE);
    let description = page.text(cx, description_key(prompt.purpose));
    let label_text = page.text(cx, keys::security::MASTER_PASSWORD);
    let input = page.input(|inputs| &inputs.verify_password);
    let mut body = div().flex().flex_col().gap(px(10.0));
    if let Some(input) = input {
        body = body.child(field(
            theme,
            label_text,
            password_field(
                theme,
                VERIFY_PASSWORD_ID,
                &input,
                prompt.submitting,
                window,
                cx,
            )
            .into_any_element(),
        ));
    }
    if let Some(error) = prompt.error.clone() {
        body = body.child(alert(theme, VERIFY_ERROR_ID, &error));
    }
    let footer = verification_footer(page, prompt.submitting, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: VERIFY_DIALOG_ID,
            trap_id: VERIFY_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        SecuritySetting::verification_key,
    )
}

impl SecuritySetting {
    /// Escape abandons the prompt, Enter verifies with the typed password.
    fn verification_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .verification
            .as_ref()
            .is_some_and(|prompt| prompt.submitting)
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_verification(cx);
                self.clear_dialog_fields(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_typed_verification(window, cx);
            }
            _ => {}
        }
    }
}

fn verification_footer(
    page: &SecuritySetting,
    submitting: bool,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let verify = page.text(cx, keys::USER_VERIFICATION_VERIFY);
    let cancel_button = button(
        VERIFY_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled: submitting,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| VERIFY_CANCEL_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(cancel);
    let verify_button = button(
        VERIFY_SUBMIT_ID,
        verify.clone(),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled: submitting,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| VERIFY_SUBMIT_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(verify);
    let footer = div().flex().gap(px(6.0));
    if submitting {
        return footer.child(cancel_button).child(verify_button);
    }
    footer
        .child(cancel_button.on_click(cx.listener(|this, _, window, cx| {
            this.cancel_verification(cx);
            this.clear_dialog_fields(window, cx);
        })))
        .child(verify_button.on_click(cx.listener(|this, _, window, cx| {
            this.submit_typed_verification(window, cx);
        })))
}
