//! The Logging status card: whether the manager is recording, how many
//! sessions it is writing, how much the logs take, and the last error with the
//! retry that starts it again.
//!
//! A window without services reports no status at all, so the card shows the
//! saved state with zeroes instead of inventing figures.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::CHECK_CIRCLE_2;
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::super::values::format_log_size;
use super::super::{
    LoggingSetting, STATUS_DISK_ID, STATUS_ERROR_ID, STATUS_RETRY_ID, STATUS_SECTION_ID,
    STATUS_SESSIONS_ID, STATUS_STATE_ID,
};

pub(super) fn status_section(
    setting: &mut LoggingSetting,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let colors = setting.theme.colors;
    let (label_size, label_line) = typography.xs();
    let (value_size, value_line) = typography.sm();
    let sessions = setting
        .status
        .as_ref()
        .map(|status| status.active_sessions)
        .unwrap_or_default();
    let disk = format_log_size(
        setting
            .status
            .as_ref()
            .map(|status| status.total_size_bytes)
            .unwrap_or_default(),
    );
    let state_key = if sessions > 0 {
        keys::logging_settings::RECORDING
    } else {
        keys::logging_settings::STOPPED
    };
    let state = setting.text(cx, state_key);
    let state_label = setting.text(cx, keys::logging_settings::STATE);
    let sessions_label = setting.text(cx, keys::logging_settings::ACTIVE_SESSIONS);
    let disk_label = setting.text(cx, keys::logging_settings::DISK_USAGE);
    let figure = |label: String, value: String, id: &'static str| {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(label_size)
                    .line_height(label_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(label),
            )
            .child(
                div()
                    .text_size(value_size)
                    .line_height(value_line)
                    .font_weight(gpui_kit::FontWeight(500.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(value),
            )
    };
    let mut panel = div().flex().flex_col().gap(px(12.0)).child(
        div()
            .flex()
            .gap(px(24.0))
            .p(px(16.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.muted, 0.2))
            .child(figure(state_label, state, STATUS_STATE_ID))
            .child(figure(
                sessions_label,
                sessions.to_string(),
                STATUS_SESSIONS_ID,
            ))
            .child(figure(disk_label, disk, STATUS_DISK_ID)),
    );
    let reported = setting
        .status
        .as_ref()
        .and_then(|status| status.last_error.clone());
    if let Some(error) = setting.status_error.clone().or(reported) {
        let retry = setting.text(cx, keys::logging_settings::RETRY);
        panel = panel.child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .id(STATUS_ERROR_ID)
                        .debug_selector(|| STATUS_ERROR_ID.to_string())
                        .min_w(px(0.0))
                        .flex_1()
                        .text_size(label_size)
                        .line_height(label_line)
                        .role(Role::Alert)
                        .text_color(hsla(colors.destructive, 1.0))
                        .child(error),
                )
                .child(
                    button(
                        STATUS_RETRY_ID,
                        retry.clone(),
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: setting.saving || setting.status_reading,
                            ..ButtonState::default()
                        },
                        setting.theme,
                    )
                    .debug_selector(|| STATUS_RETRY_ID.to_string())
                    .role(Role::Button)
                    .aria_label(retry)
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                ),
        );
    }
    settings_section(
        SettingsSectionSpec {
            id: STATUS_SECTION_ID,
            icon: Some(CHECK_CIRCLE_2),
            title: setting.text(cx, keys::logging_settings::STATUS),
            description: None,
            theme: setting.theme,
            typography,
        },
        vec![panel.into_any_element()],
    )
    .track_focus(&setting.status_focus)
}
