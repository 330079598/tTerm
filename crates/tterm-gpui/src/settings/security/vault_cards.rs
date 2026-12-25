//! The saved-password cards above the list: the storage mode and its alerts,
//! the first master password, the unlock form and the failed automatic unlock.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::Variant;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::view_common::{action_button, badge, card, card_heading, field, hint, password_field};
use super::{
    CHOOSE_PASSWORD_CANCEL_ID, CHOOSE_PASSWORD_CARD_ID, CHOOSE_PASSWORD_CONFIRM_ID,
    CHOOSE_PASSWORD_NEW_ID, CHOOSE_PASSWORD_SUBMIT_ID, KEYRING_ALERT_ID, MODE_DESCRIPTION_ID,
    MODE_MEMORY_ID, MODE_PASSWORD_ID, MODE_ROW_ID, MODE_SYSTEM_ID, STATUS_BADGE_ID,
    STATUS_MESSAGE_ID, STATUS_ROW_ID, STORAGE_SECTION_ID, SecuritySetting,
};

/// The three unlock methods, in the order the selector offers them.
const MODES: [(&str, &str, TranslationKey); 3] = [
    (MODE_SYSTEM_ID, "system", keys::security::MODE_SYSTEM),
    (MODE_PASSWORD_ID, "password", keys::security::MODE_PASSWORD),
    (MODE_MEMORY_ID, "memory", keys::security::MODE_MEMORY),
];

/// Where saved passwords are kept, whether they are unlocked now and which
/// unlock method this device uses.
pub(super) fn secret_storage_section(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::security::VAULT_TITLE);
    let description = page.text(cx, keys::security::VAULT_DESCRIPTION);
    let status_title = page.text(cx, keys::security::VAULT_STATUS);
    let status = status_label(page, cx);
    let message = page.state.status.message.clone().unwrap_or_default();
    let emphasised = page.state.status.unlocked && page.state.storage_mode() != "memory";
    let mode = page.state.storage_mode().to_string();
    let selected = if page.state.choosing_password_mode {
        "password".to_string()
    } else {
        mode.clone()
    };
    let mode_title = page.text(cx, keys::security::STORAGE_MODE);
    let mode_description = page.text(cx, mode_description_key(&mode));
    let disabled = page.state.busy() || page.state.status.migration_pending;
    let keyring_available = page.state.status.keyring_available;
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for (id, value, label_key) in MODES {
        let label = page.text(cx, label_key);
        let chosen = value == selected;
        let chip_disabled = disabled || (value == "system" && !keyring_available);
        chips = chips.child(mode_chip(
            theme,
            id,
            label,
            chosen,
            chip_disabled,
            value,
            cx,
        ));
    }
    let mut status_details = div()
        .flex()
        .min_w(px(0.0))
        .flex_1()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .child(status_title),
        );
    if !message.is_empty() {
        status_details = status_details.child(
            div()
                .id(STATUS_MESSAGE_ID)
                .debug_selector(|| STATUS_MESSAGE_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(message),
        );
    }
    let status_row = div()
        .id(STATUS_ROW_ID)
        .debug_selector(|| STATUS_ROW_ID.to_string())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(status_details)
        .child(badge(
            theme,
            STATUS_BADGE_ID.to_string(),
            status,
            emphasised,
        ));
    card(theme)
        .id(STORAGE_SECTION_ID)
        .debug_selector(|| STORAGE_SECTION_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(card_heading(theme, title, description))
        .child(status_row)
        .child(
            div()
                .id(MODE_ROW_ID)
                .debug_selector(|| MODE_ROW_ID.to_string())
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .child(mode_title),
                )
                .child(
                    div()
                        .id(MODE_DESCRIPTION_ID)
                        .debug_selector(|| MODE_DESCRIPTION_ID.to_string())
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(mode_description),
                )
                .child(chips),
        )
}

/// One unlock-method choice, drawn as a bordered chip.
fn mode_chip(
    theme: Theme,
    id: &'static str,
    label: String,
    selected: bool,
    disabled: bool,
    mode: &'static str,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if disabled {
                return;
            }
            // The fields never outlive the switch, so a typed master password
            // cannot be submitted by the form the other mode shows.
            this.clear_vault_fields(window, cx);
            this.request_storage_mode(mode, cx);
        }))
        .child(label)
}

/// The alert shown when this device has no reachable credential store.
pub(super) fn keyring_alert(page: &SecuritySetting, cx: &App) -> Stateful<Div> {
    let colors = page.theme.colors;
    let title = page.text(cx, keys::security::KEYRING_UNAVAILABLE);
    let description = page.text(cx, keys::security::KEYRING_UNAVAILABLE_DESCRIPTION);
    div()
        .id(KEYRING_ALERT_ID)
        .debug_selector(|| KEYRING_ALERT_ID.to_string())
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.warning, 0.4))
        .bg(hsla(colors.warning, 0.1))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(gpui_kit::FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .child(description),
        )
}

/// The first master password password mode needs.
pub(super) fn choose_password_card(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let busy = page.state.busy();
    let title = page.text(cx, keys::security::CHOOSE_PASSWORD_TITLE);
    let description = page.text(cx, keys::security::CHOOSE_PASSWORD_DESCRIPTION);
    let new_label = page.text(cx, keys::security::NEW_PASSWORD);
    let confirm_label = page.text(cx, keys::security::CONFIRM_NEW_PASSWORD);
    let submit = page.text(cx, keys::security::SWITCH_TO_PASSWORD);
    let cancel = page.text(cx, keys::security::CANCEL);
    let new = page.input(|inputs| &inputs.choose_password);
    let confirm = page.input(|inputs| &inputs.choose_confirm);
    let new_text = page.input_text(cx, |inputs| &inputs.choose_password);
    let confirm_text = page.input_text(cx, |inputs| &inputs.choose_confirm);
    let ready = !busy && !new_text.is_empty() && new_text == confirm_text;
    let mut body =
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card_heading(theme, title, description));
    if let Some(new) = new {
        body = body.child(field(
            theme,
            new_label,
            password_field(theme, CHOOSE_PASSWORD_NEW_ID, &new, busy, window, cx)
                .into_any_element(),
        ));
    }
    if let Some(confirm) = confirm {
        body = body.child(field(
            theme,
            confirm_label,
            password_field(
                theme,
                CHOOSE_PASSWORD_CONFIRM_ID,
                &confirm,
                busy,
                window,
                cx,
            )
            .into_any_element(),
        ));
    }
    if !confirm_text.is_empty() && new_text != confirm_text {
        body = body.child(hint(
            theme,
            page.text(cx, keys::security::PASSWORD_MISMATCH),
        ));
    }
    card(theme)
        .id(CHOOSE_PASSWORD_CARD_ID)
        .debug_selector(|| CHOOSE_PASSWORD_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(body)
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .child(action_button(
                    theme,
                    CHOOSE_PASSWORD_SUBMIT_ID.to_string(),
                    submit,
                    Variant::Default,
                    !ready,
                    cx,
                    |this, window, cx| this.submit_choose_password(window, cx),
                ))
                .child(action_button(
                    theme,
                    CHOOSE_PASSWORD_CANCEL_ID.to_string(),
                    cancel,
                    Variant::Outline,
                    busy,
                    cx,
                    |this, window, cx| {
                        this.clear_vault_fields(window, cx);
                        this.cancel_password_mode(cx);
                    },
                )),
        )
}

/// The status badge's text, following the web client's order.
fn status_label(page: &SecuritySetting, cx: &App) -> String {
    let status = &page.state.status;
    let key = if status.migration_pending {
        keys::security::STATUS_PENDING
    } else if status.storage_mode == "memory" {
        keys::security::STATUS_DISABLED
    } else if status.unlocked {
        keys::security::STATUS_UNLOCKED
    } else {
        keys::security::STATUS_LOCKED
    };
    page.text(cx, key)
}

pub(super) fn mode_description_key(mode: &str) -> TranslationKey {
    match mode {
        "password" => keys::security::MODE_DESCRIPTION_PASSWORD,
        "memory" => keys::security::MODE_DESCRIPTION_MEMORY,
        _ => keys::security::MODE_DESCRIPTION_SYSTEM,
    }
}
