//! The confirmation the input-recording switch opens.
//!
//! Recording input writes what the user types, including passwords typed at
//! prompts that do not echo, so the switch never saves on its own. This card
//! shows the warning and two answers: agreeing saves the edit with the
//! confirmation the config file checks, and cancelling changes nothing.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Role, TestSupportExt as _, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::LoggingSetting;

/// The card and the two answers the route tests look up.
pub(super) const CONFIRM_ID: &str = "settings-logging-record-confirm";
pub(super) const CONFIRM_BUTTON_ID: &str = "settings-logging-record-confirm-button";
pub(super) const CANCEL_BUTTON_ID: &str = "settings-logging-record-cancel-button";

/// The warning shown before input recording is stored.
pub(super) fn confirm_card(
    setting: &mut LoggingSetting,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> impl IntoElement {
    let theme = setting.theme.with_card_alpha(1.0);
    let colors = theme.colors;
    let (title_size, title_line) = typography.sm();
    let (body_size, body_line) = typography.xs();
    let title = setting.text(cx, keys::logging_settings::RECORD_INPUT_CONFIRM_TITLE);
    let description = setting.text(cx, keys::logging_settings::RECORD_INPUT_CONFIRM_DESCRIPTION);
    let confirm = setting.text(cx, keys::logging_settings::RECORD_INPUT_CONFIRM);
    let cancel = setting.text(cx, keys::COMMON_CANCEL);
    let disabled = setting.saving;
    div()
        .id(CONFIRM_ID)
        .debug_selector(|| CONFIRM_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .rounded(px(12.0))
        .border(px(1.0))
        .border_color(hsla(colors.warning, 1.0))
        .bg(hsla(colors.card, 1.0))
        .p(px(16.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(12.0))
                .child(div().mt(px(2.0)).flex_none().child(icon(
                    TRIANGLE_ALERT,
                    hsla(colors.warning, 1.0),
                    16.0,
                )))
                .child(
                    div()
                        .flex()
                        .min_w(px(0.0))
                        .flex_col()
                        .child(
                            div()
                                .text_size(title_size)
                                .line_height(title_line)
                                .font_weight(gpui_kit::FontWeight(600.0))
                                .text_color(hsla(colors.foreground, 1.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .mt(px(4.0))
                                .text_size(body_size)
                                .line_height(body_line)
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(
                    button(
                        CANCEL_BUTTON_ID,
                        cancel.clone(),
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled,
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| CANCEL_BUTTON_ID.to_string())
                    .role(Role::Button)
                    .aria_label(cancel)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_record_input(cx)))
                    .test_support(),
                )
                .child(
                    button(
                        CONFIRM_BUTTON_ID,
                        confirm.clone(),
                        Variant::Default,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled,
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| CONFIRM_BUTTON_ID.to_string())
                    .role(Role::Button)
                    .aria_label(confirm)
                    .on_click(cx.listener(|this, _, _, cx| this.confirm_record_input(cx)))
                    .test_support(),
                ),
        )
        .test_support()
}
