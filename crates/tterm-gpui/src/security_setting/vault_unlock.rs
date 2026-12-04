//! The unlock and failed-automatic-unlock cards, which share the password
//! form and the retry-or-reset choice.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::Variant;

use super::state::{UnlockPurpose, VaultAction};
use super::view_common::{action_button, alert, card, card_heading, field, hint, password_field};
use super::{
    SYSTEM_UNLOCK_CARD_ID, SYSTEM_UNLOCK_RESET_ID, SYSTEM_UNLOCK_RETRY_ID, SecuritySetting,
    UNLOCK_CARD_ID, UNLOCK_CONFIRM_PASSWORD_ID, UNLOCK_NEW_PASSWORD_ID, UNLOCK_PASSWORD_ID,
    UNLOCK_SUBMIT_ID, VAULT_ERROR_ID,
};

/// Unlocking, migrating, setting the first master password or recovering it.
pub(super) fn unlock_card(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> Option<Stateful<Div>> {
    let purpose = page.state.unlock_purpose()?;
    let theme = page.theme;
    let busy = page.state.busy();
    let unlocking = page.state.busy_action == Some(VaultAction::Unlock);
    let filled = if purpose == UnlockPurpose::SetPassword {
        !page
            .input_text(cx, |inputs| &inputs.unlock_new_password)
            .is_empty()
            && !page
                .input_text(cx, |inputs| &inputs.unlock_confirm_password)
                .is_empty()
    } else {
        !page
            .input_text(cx, |inputs| &inputs.unlock_password)
            .is_empty()
    };
    let title = page.text(
        cx,
        match purpose {
            UnlockPurpose::Migrate => keys::security::MIGRATION_TITLE,
            UnlockPurpose::SetPassword => keys::security::SET_MASTER_PASSWORD_TITLE,
            _ => keys::security::UNLOCK_TITLE,
        },
    );
    let mut body = div().flex().flex_col().gap(px(12.0)).child(
        div().flex().flex_col().gap(px(3.0)).child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(gpui_kit::FontWeight(600.0))
                .child(title),
        ),
    );
    if purpose != UnlockPurpose::Unlock {
        body = body.child(hint(
            theme,
            page.text(
                cx,
                match purpose {
                    UnlockPurpose::Migrate => keys::security::MIGRATION_DESCRIPTION,
                    UnlockPurpose::SetPassword => keys::security::SET_MASTER_PASSWORD_DESCRIPTION,
                    _ => keys::security::UNLOCK_RECOVERY_DESCRIPTION,
                },
            ),
        ));
    }
    if purpose == UnlockPurpose::SetPassword {
        let new = page.input(|inputs| &inputs.unlock_new_password);
        let confirm = page.input(|inputs| &inputs.unlock_confirm_password);
        let new_label = page.text(cx, keys::security::NEW_PASSWORD);
        let confirm_label = page.text(cx, keys::security::CONFIRM_NEW_PASSWORD);
        if let Some(new) = new {
            body = body.child(field(
                theme,
                new_label,
                password_field(theme, UNLOCK_NEW_PASSWORD_ID, &new, busy, window, cx)
                    .into_any_element(),
            ));
        }
        if let Some(confirm) = confirm {
            body = body.child(field(
                theme,
                confirm_label,
                password_field(
                    theme,
                    UNLOCK_CONFIRM_PASSWORD_ID,
                    &confirm,
                    busy,
                    window,
                    cx,
                )
                .into_any_element(),
            ));
        }
    } else if let Some(password) = page.input(|inputs| &inputs.unlock_password) {
        let label_text = page.text(cx, keys::security::MASTER_PASSWORD);
        body = body.child(field(
            theme,
            label_text,
            password_field(theme, UNLOCK_PASSWORD_ID, &password, busy, window, cx)
                .into_any_element(),
        ));
    }
    let label_text = page.text(
        cx,
        match (unlocking, purpose) {
            (true, UnlockPurpose::Migrate) => keys::security::MIGRATING,
            (true, _) => keys::security::UNLOCKING,
            (false, UnlockPurpose::Migrate) => keys::security::MIGRATE,
            (false, UnlockPurpose::SetPassword) => keys::security::SET_PASSWORD,
            (false, _) => keys::security::UNLOCK,
        },
    );
    Some(
        card(theme)
            .id(UNLOCK_CARD_ID)
            .debug_selector(|| UNLOCK_CARD_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(body)
            .child(div().flex().gap(px(8.0)).child(action_button(
                theme,
                UNLOCK_SUBMIT_ID.to_string(),
                label_text,
                Variant::Default,
                busy || !filled,
                cx,
                |this, window, cx| this.submit_unlock(window, cx),
            ))),
    )
}

/// Automatic unlock failed: try the credential store again or start over.
pub(super) fn system_unlock_failed_card(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let busy = page.state.busy();
    let has_master_password = page.state.status.has_master_password;
    let keyring_available = page.state.status.keyring_available;
    let title = page.text(
        cx,
        if has_master_password {
            keys::security::RESET_FORGOT_RECOVERY_TITLE
        } else {
            keys::security::SYSTEM_UNLOCK_FAILED_TITLE
        },
    );
    let description = page.text(cx, keys::security::SYSTEM_UNLOCK_FAILED_DESCRIPTION);
    let retry = page.text(cx, keys::security::RETRY_SYSTEM_UNLOCK);
    let reset = page.text(cx, keys::security::RESET);
    card(theme)
        .id(SYSTEM_UNLOCK_CARD_ID)
        .debug_selector(|| SYSTEM_UNLOCK_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(card_heading(theme, title, description))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.0))
                .child(action_button(
                    theme,
                    SYSTEM_UNLOCK_RETRY_ID.to_string(),
                    retry,
                    Variant::Outline,
                    busy,
                    cx,
                    |this, _, cx| this.retry_system_unlock(cx),
                ))
                .child(action_button(
                    theme,
                    SYSTEM_UNLOCK_RESET_ID.to_string(),
                    reset,
                    Variant::Destructive,
                    busy || !keyring_available,
                    cx,
                    |this, _, cx| this.request_reset_saved_passwords(cx),
                )),
        )
}

/// The alert that names the last failed secret-store action.
pub(super) fn vault_error_alert(page: &SecuritySetting, error: &str, cx: &App) -> Stateful<Div> {
    let title = page.text(cx, keys::security::VAULT_TITLE);
    alert(page.theme, VAULT_ERROR_ID, &format!("{title}: {error}"))
}
