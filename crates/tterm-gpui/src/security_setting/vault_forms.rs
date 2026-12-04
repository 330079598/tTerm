//! The master-password cards: locking, changing or setting the recovery
//! password, and asking for it on startup.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::Variant;
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::state::VaultAction;
use super::view_common::{action_button, card, field, hint, password_field};
use super::{
    CHANGE_PASSWORD_ID, CONFIRM_PASSWORD_ID, CURRENT_PASSWORD_ID, LOCK_BUTTON_ID, LOCK_CARD_ID,
    MASTER_PASSWORD_CARD_ID, NEW_PASSWORD_ID, RECOVERY_IS_SET_ID, REMOVE_RECOVERY_ID,
    STARTUP_PROMPT_CARD_ID, STARTUP_PROMPT_SWITCH_ID, SecuritySetting,
};

/// Locks saved passwords again while password mode is unlocked.
pub(super) fn lock_card(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let busy = page.state.busy();
    let locking = page.state.busy_action == Some(VaultAction::Lock);
    let title = page.text(cx, keys::security::LOCK);
    let description = page.text(cx, keys::security::LOCKED_DESCRIPTION);
    let label_text = page.text(cx, keys::security::LOCK);
    card(theme)
        .id(LOCK_CARD_ID)
        .debug_selector(|| LOCK_CARD_ID.to_string())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .flex_1()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(gpui_kit::FontWeight(600.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(action_button(
            theme,
            LOCK_BUTTON_ID.to_string(),
            label_text,
            Variant::Outline,
            busy || locking,
            cx,
            |this, window, cx| {
                this.clear_vault_fields(window, cx);
                this.lock(cx);
            },
        ))
}

/// Changing the master password, or setting and removing the recovery one.
pub(super) fn master_password_card(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let busy = page.state.busy();
    let system = page.state.storage_mode() == "system";
    let has_master_password = page.state.status.has_master_password;
    let title = page.text(
        cx,
        if system {
            keys::security::RECOVERY_TITLE
        } else {
            keys::security::CHANGE_PASSWORD
        },
    );
    let description = page.text(
        cx,
        if system {
            keys::security::RECOVERY_DESCRIPTION
        } else {
            keys::security::CHANGE_PASSWORD_DESCRIPTION
        },
    );
    let current = page.input(|inputs| &inputs.current_password);
    let new = page.input(|inputs| &inputs.new_password);
    let confirm = page.input(|inputs| &inputs.confirm_password);
    let current_text = page.input_text(cx, |inputs| &inputs.current_password);
    let new_text = page.input_text(cx, |inputs| &inputs.new_password);
    let confirm_text = page.input_text(cx, |inputs| &inputs.confirm_password);
    let current_label = page.text(cx, keys::security::CURRENT_PASSWORD);
    let new_label = page.text(cx, keys::security::NEW_PASSWORD);
    let confirm_label = page.text(cx, keys::security::CONFIRM_NEW_PASSWORD);
    let changing = page.state.busy_action == Some(VaultAction::ChangePassword);
    let setting = page.state.busy_action == Some(VaultAction::SetRecovery);
    let submit_label = match (has_master_password, changing, setting) {
        (true, true, _) => page.text(cx, keys::security::CHANGING_PASSWORD),
        (true, _, _) => page.text(cx, keys::security::CHANGE_PASSWORD),
        (false, _, true) => page.text(cx, keys::security::SETTING_PASSWORD),
        (false, _, _) => page.text(cx, keys::security::SET_RECOVERY),
    };
    let remove_label = page.text(cx, keys::security::REMOVE_RECOVERY);
    let mut heading = div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(gpui_kit::FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        );
    if system && has_master_password {
        heading = heading.child(
            div()
                .id(RECOVERY_IS_SET_ID)
                .debug_selector(|| RECOVERY_IS_SET_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .child(page.text(cx, keys::security::RECOVERY_IS_SET)),
        );
    }
    let mut body = div().flex().flex_col().gap(px(12.0)).child(heading);
    if has_master_password && let Some(current) = current {
        body = body.child(field(
            theme,
            current_label,
            password_field(theme, CURRENT_PASSWORD_ID, &current, busy, window, cx)
                .into_any_element(),
        ));
    }
    if let Some(new) = new {
        body = body.child(field(
            theme,
            new_label,
            password_field(theme, NEW_PASSWORD_ID, &new, busy, window, cx).into_any_element(),
        ));
    }
    if let Some(confirm) = confirm {
        body = body.child(field(
            theme,
            confirm_label,
            password_field(theme, CONFIRM_PASSWORD_ID, &confirm, busy, window, cx)
                .into_any_element(),
        ));
    }
    if !confirm_text.is_empty() && new_text != confirm_text {
        body = body.child(hint(
            theme,
            page.text(cx, keys::security::PASSWORD_MISMATCH),
        ));
    }
    let ready = if has_master_password {
        !busy && !current_text.is_empty() && !new_text.is_empty() && !confirm_text.is_empty()
    } else {
        !busy && !new_text.is_empty() && !confirm_text.is_empty()
    };
    let mut actions = div().flex().flex_wrap().gap(px(8.0)).child(action_button(
        theme,
        CHANGE_PASSWORD_ID.to_string(),
        submit_label,
        Variant::Default,
        !ready,
        cx,
        |this, window, cx| this.submit_master_password(window, cx),
    ));
    if system && has_master_password {
        actions = actions.child(action_button(
            theme,
            REMOVE_RECOVERY_ID.to_string(),
            remove_label,
            Variant::Outline,
            busy,
            cx,
            |this, _, cx| this.request_remove_recovery(cx),
        ));
    }
    card(theme)
        .id(MASTER_PASSWORD_CARD_ID)
        .debug_selector(|| MASTER_PASSWORD_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(body)
        .child(actions)
}

/// Whether this device asks for the master password on startup.
pub(super) fn startup_prompt_card(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::security::PROMPT_UNLOCK_ON_STARTUP);
    let description = page.text(cx, keys::security::PROMPT_UNLOCK_ON_STARTUP_DESCRIPTION);
    let checked = page.state.prompt_unlock_on_startup;
    let disabled = page.state.busy();
    let entity = cx.entity().downgrade();
    let control = switch(
        STARTUP_PROMPT_SWITCH_ID,
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| {
                if this.state.prompt_unlock_on_startup != next {
                    this.toggle_prompt_unlock_on_startup(next, cx);
                }
            });
        },
    )
    .flex_shrink_0()
    .debug_selector(|| STARTUP_PROMPT_SWITCH_ID.to_string())
    .accessibility_label(title.clone());
    card(theme)
        .id(STARTUP_PROMPT_CARD_ID)
        .debug_selector(|| STARTUP_PROMPT_CARD_ID.to_string())
        .flex()
        .items_start()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .flex_1()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(gpui_kit::FontWeight(600.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(control)
}
