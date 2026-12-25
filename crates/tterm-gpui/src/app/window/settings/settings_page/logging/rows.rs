//! Rendering for the Logging page: the two switches that decide what is
//! written, the input-recording warning, and the stack of cards the page shows.
//!
//! Every card is the shared `SettingsSection` over `SettingsRow` cards, so the
//! page keeps the reference layout: the control on the right, the text fields
//! full width below their labels, and the accepted range or example under the
//! field. The storage and cleanup cards live in [`field_rows`], and the status
//! card in [`status_rows`], so no one file carries the whole page.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FocusHandle, Role, Stateful, TestSupportExt as _, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{FILE, TRIANGLE_ALERT, icon};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use self::field_rows::{cleanup_section, storage_section};
use self::status_rows::status_section;
use super::values::LoggingValues;
use super::{
    BROWSE_BUTTON_ID, BROWSE_ROW_ID, ENABLED_ROW_ID, ENABLED_SWITCH_ID, ERROR_ID, LoggingSetting,
    RECORD_INPUT_ROW_ID, RECORD_INPUT_SWITCH_ID, SECTION_ID, SECURITY_NOTICE_ID,
};

mod field_rows;
mod status_rows;

/// Renders every Logging preference as one stack of cards.
pub(super) fn section(
    setting: &mut LoggingSetting,
    values: &LoggingValues,
    _window: &mut Window,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let typography = setting.typography(cx);
    let mut root = div()
        .id(SECTION_ID)
        .debug_selector(|| SECTION_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(24.0))
        .track_focus(&setting.root_focus);
    if let Some(error) = setting.error.clone() {
        root = root.child(error_banner(setting.theme, typography, &error));
    }
    root.child(intro_section(setting, values, typography, cx))
        .child(security_notice(setting, values, typography, cx))
        .children(
            setting
                .confirming_record_input
                .then(|| super::dialogs::confirm_card(setting, typography, cx)),
        )
        .child(storage_section(setting, values, typography, cx))
        .child(cleanup_section(setting, values, typography, cx))
        .child(status_section(setting, typography, cx))
}

/// The two switches that decide what is written at all, followed by the row
/// that opens the saved-log library.
fn intro_section(
    setting: &mut LoggingSetting,
    values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let enabled = switch_row(
        setting,
        SwitchSpec {
            row_id: ENABLED_ROW_ID,
            switch_id: ENABLED_SWITCH_ID,
            title: keys::logging_settings::ENABLED,
            description: keys::logging_settings::ENABLED_DESC,
            checked: values.enabled,
            disabled: setting.saving,
            focus: setting.enabled_focus.clone(),
            on_change: LoggingSetting::set_enabled,
        },
        typography,
        cx,
    );
    let record_input = switch_row(
        setting,
        SwitchSpec {
            row_id: RECORD_INPUT_ROW_ID,
            switch_id: RECORD_INPUT_SWITCH_ID,
            title: keys::logging_settings::RECORD_INPUT,
            description: keys::logging_settings::RECORD_INPUT_DESC,
            checked: values.record_input,
            disabled: setting.saving,
            focus: setting.record_input_focus.clone(),
            on_change: LoggingSetting::set_record_input,
        },
        typography,
        cx,
    );
    let browse_label = setting.text(cx, keys::logging_settings::BROWSE_BUTTON);
    let browse = settings_row(SettingsRowSpec {
        id: BROWSE_ROW_ID,
        title: setting.text(cx, keys::logging_settings::BROWSE),
        description: Some(setting.text(cx, keys::logging_settings::BROWSE_DESC)),
        icon: None,
        action: Some(
            button(
                BROWSE_BUTTON_ID,
                browse_label.clone(),
                Variant::Outline,
                ButtonSize::Sm,
                ButtonState {
                    disabled: setting.saving,
                    ..ButtonState::default()
                },
                setting.theme,
            )
            .track_focus(&setting.browse_focus)
            .debug_selector(|| BROWSE_BUTTON_ID.to_string())
            .role(Role::Button)
            .aria_label(browse_label)
            .on_click(cx.listener(|this, _, _, cx| this.browse_logs(cx)))
            .test_support()
            .into_any_element(),
        ),
        body: None,
        theme: setting.theme,
        typography,
    });
    settings_section(
        SettingsSectionSpec {
            id: "settings-logging-general",
            icon: Some(FILE),
            title: setting.text(cx, keys::logging_settings::TITLE),
            description: Some(setting.text(cx, keys::logging_settings::DESCRIPTION)),
            theme: setting.theme,
            typography,
        },
        vec![
            enabled.into_any_element(),
            record_input.into_any_element(),
            browse.into_any_element(),
        ],
    )
}

/// The warning that stays on the page whichever way input recording is set.
fn security_notice(
    setting: &LoggingSetting,
    values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let colors = setting.theme.colors;
    let (title_size, title_line) = typography.sm();
    let (body_size, body_line) = typography.xs();
    let key = if values.record_input {
        keys::logging_settings::SECURITY_DESCRIPTION_INPUT
    } else {
        keys::logging_settings::SECURITY_DESCRIPTION
    };
    card(setting.theme)
        .id(SECURITY_NOTICE_ID)
        .debug_selector(|| SECURITY_NOTICE_ID.to_string())
        .p(px(16.0))
        .border_color(hsla(colors.warning, 1.0))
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
                        .child(setting.text(cx, keys::logging_settings::SECURITY_TITLE)),
                )
                .child(
                    div()
                        .mt(px(4.0))
                        .text_size(body_size)
                        .line_height(body_line)
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(setting.text(cx, key)),
                ),
        )
}

/// One switch row that saves the value it flips to.
pub(super) struct SwitchSpec {
    row_id: &'static str,
    switch_id: &'static str,
    title: TranslationKey,
    description: TranslationKey,
    checked: bool,
    disabled: bool,
    focus: FocusHandle,
    on_change: fn(&mut LoggingSetting, bool, &mut Context<LoggingSetting>),
}

pub(super) fn switch_row(
    setting: &LoggingSetting,
    spec: SwitchSpec,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let SwitchSpec {
        row_id,
        switch_id,
        title,
        description,
        checked,
        disabled,
        focus,
        on_change,
    } = spec;
    let label = setting.text(cx, title);
    let entity = cx.entity().downgrade();
    let switch_label = label.clone();
    let control = switch(
        switch_id,
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        setting.theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| on_change(this, next, cx));
        },
    )
    .track_focus(&focus)
    .flex_shrink_0()
    .debug_selector(move || switch_id.to_string())
    .accessibility_label(switch_label);
    settings_row(SettingsRowSpec {
        id: row_id,
        title: label,
        description: Some(setting.text(cx, description)),
        icon: None,
        action: Some(control.into_any_element()),
        body: None,
        theme: setting.theme,
        typography,
    })
}

/// The banner that shows a failed write above the cards.
fn error_banner(theme: Theme, typography: UiTypography, message: &str) -> Stateful<Div> {
    let colors = theme.colors;
    let (body_size, line) = typography.xs();
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
        .role(Role::Alert)
        .text_size(body_size)
        .line_height(line)
        .text_color(hsla(colors.destructive, 1.0))
        .child(message.to_string())
}
