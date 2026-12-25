//! The storage and cleanup cards: where files go, their format and name, the
//! size each part may reach, and when old logs are deleted.
//!
//! The four text fields commit on Enter or blur instead of every keystroke, so
//! the row under each field shows its accepted range or the file name the
//! template produces. A refused draft keeps its text and shows the message the
//! page's commit decided on.

use gpui_kit::component::Size;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FocusHandle, Role, Stateful, TestSupportExt as _, div, px};
use tterm_core::config::limits::TERMINAL_LOG_MAX_TOTAL_MB;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{CLOCK_3, HARD_DRIVE};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::super::fields::LoggingField;
use super::super::values::{LogFormat, LoggingValues, MAX_RETENTION_DAYS, template_example};
use super::super::{
    CHOOSE_DIRECTORY_ID, CLEANUP_SECTION_ID, COMPRESS_ROW_ID, COMPRESS_SWITCH_ID, DIRECTORY_ROW_ID,
    DIRECTORY_VALUE_ID, FILE_SIZE_ROW_ID, FORMAT_GROUP_ID, FORMAT_ROW_ID, LoggingSetting,
    MAX_TOTAL_ROW_ID, NAME_ROW_ID, OPEN_DIRECTORY_ID, PLAIN_TIMESTAMPS_ROW_ID,
    PLAIN_TIMESTAMPS_SWITCH_ID, RETENTION_ROW_ID, STORAGE_SECTION_ID, format_selector,
};
use super::{SwitchSpec, switch_row};

/// The height of the text fields, which the reference page sets to `h-8`.
const FIELD_HEIGHT: f32 = 32.0;
/// The width of the three format choices.
const FORMAT_WIDTH: f32 = 320.0;

pub(super) fn storage_section(
    setting: &mut LoggingSetting,
    values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let directory = directory_row(setting, typography, cx);
    let format = format_row(setting, values, typography, cx);
    let plain_timestamps = switch_row(
        setting,
        SwitchSpec {
            row_id: PLAIN_TIMESTAMPS_ROW_ID,
            switch_id: PLAIN_TIMESTAMPS_SWITCH_ID,
            title: keys::logging_settings::PLAIN_TIMESTAMPS,
            description: keys::logging_settings::PLAIN_TIMESTAMPS_DESC,
            checked: values.plain_timestamps,
            disabled: setting.saving || values.format == LogFormat::Raw,
            focus: setting.plain_timestamps_focus.clone(),
            on_change: LoggingSetting::set_plain_timestamps,
        },
        typography,
        cx,
    );
    let name = name_row(setting, values, typography, cx);
    let range = setting.text(cx, keys::logging_settings::SIZE_RANGE);
    let file_size = field_row(
        setting,
        FieldSpec {
            row_id: FILE_SIZE_ROW_ID,
            field: LoggingField::MaxFileSize,
            title: keys::logging_settings::MAX_FILE_SIZE,
            description: keys::logging_settings::MAX_FILE_SIZE_DESC,
            unit: Some("MiB".to_string()),
            hint: Some(range),
            focus: setting.size_focus.clone(),
        },
        typography,
        cx,
    );
    let compress = switch_row(
        setting,
        SwitchSpec {
            row_id: COMPRESS_ROW_ID,
            switch_id: COMPRESS_SWITCH_ID,
            title: keys::logging_settings::COMPRESS,
            description: keys::logging_settings::COMPRESS_DESC,
            checked: values.compress,
            disabled: setting.saving,
            focus: setting.compress_focus.clone(),
            on_change: LoggingSetting::set_compress,
        },
        typography,
        cx,
    );
    settings_section(
        SettingsSectionSpec {
            id: STORAGE_SECTION_ID,
            icon: Some(HARD_DRIVE),
            title: setting.text(cx, keys::logging_settings::STORAGE),
            description: None,
            theme: setting.theme,
            typography,
        },
        vec![
            directory.into_any_element(),
            format.into_any_element(),
            plain_timestamps.into_any_element(),
            name.into_any_element(),
            file_size.into_any_element(),
            compress.into_any_element(),
        ],
    )
}

pub(super) fn cleanup_section(
    setting: &mut LoggingSetting,
    _values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let retention_range = setting.text_argument(
        cx,
        keys::logging_settings::RETENTION_DAYS_RANGE,
        "max",
        ArgumentValue::Number(f64::from(MAX_RETENTION_DAYS)),
    );
    let total_range = setting.text_argument(
        cx,
        keys::logging_settings::MAX_TOTAL_SIZE_RANGE,
        "max",
        ArgumentValue::Number(f64::from(TERMINAL_LOG_MAX_TOTAL_MB)),
    );
    let days = setting.text(cx, keys::logging_settings::DAYS_UNIT);
    let retention = field_row(
        setting,
        FieldSpec {
            row_id: RETENTION_ROW_ID,
            field: LoggingField::RetentionDays,
            title: keys::logging_settings::RETENTION_DAYS,
            description: keys::logging_settings::RETENTION_DAYS_DESC,
            unit: Some(days),
            hint: Some(retention_range),
            focus: setting.retention_focus.clone(),
        },
        typography,
        cx,
    );
    let max_total = field_row(
        setting,
        FieldSpec {
            row_id: MAX_TOTAL_ROW_ID,
            field: LoggingField::MaxTotalMb,
            title: keys::logging_settings::MAX_TOTAL_SIZE,
            description: keys::logging_settings::MAX_TOTAL_SIZE_DESC,
            unit: Some("MiB".to_string()),
            hint: Some(total_range),
            focus: setting.max_total_focus.clone(),
        },
        typography,
        cx,
    );
    settings_section(
        SettingsSectionSpec {
            id: CLEANUP_SECTION_ID,
            icon: Some(CLOCK_3),
            title: setting.text(cx, keys::logging_settings::CLEANUP),
            description: Some(setting.text(cx, keys::logging_settings::CLEANUP_DESC)),
            theme: setting.theme,
            typography,
        },
        vec![retention.into_any_element(), max_total.into_any_element()],
    )
}

fn directory_row(
    setting: &mut LoggingSetting,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let colors = setting.theme.colors;
    let directory = setting.directory(cx);
    let choose = setting.text(cx, keys::logging_settings::CHOOSE);
    let open = setting.text(cx, keys::logging_settings::OPEN_DIRECTORY);
    let (body_size, body_line) = typography.xs();
    let shown = directory.trim().to_string();
    let body = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .id(DIRECTORY_VALUE_ID)
                .debug_selector(|| DIRECTORY_VALUE_ID.to_string())
                .truncate()
                .font_family("monospace")
                .text_size(body_size)
                .line_height(body_line)
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(shown),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .child(
                    button(
                        CHOOSE_DIRECTORY_ID,
                        choose.clone(),
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: setting.saving,
                            ..ButtonState::default()
                        },
                        setting.theme,
                    )
                    .debug_selector(|| CHOOSE_DIRECTORY_ID.to_string())
                    .role(Role::Button)
                    .aria_label(choose)
                    .on_click(cx.listener(|this, _, window, cx| this.choose_directory(window, cx)))
                    .test_support(),
                )
                .child(
                    button(
                        OPEN_DIRECTORY_ID,
                        open.clone(),
                        Variant::Outline,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: setting.saving || directory.trim().is_empty(),
                            ..ButtonState::default()
                        },
                        setting.theme,
                    )
                    .debug_selector(|| OPEN_DIRECTORY_ID.to_string())
                    .role(Role::Button)
                    .aria_label(open)
                    .on_click(cx.listener(|this, _, _, cx| this.open_directory(cx)))
                    .test_support(),
                ),
        );
    settings_row(SettingsRowSpec {
        id: DIRECTORY_ROW_ID,
        title: setting.text(cx, keys::logging_settings::DIRECTORY),
        description: Some(setting.text(cx, keys::logging_settings::DIRECTORY_DESC)),
        icon: None,
        action: None,
        body: Some(body.into_any_element()),
        theme: setting.theme,
        typography,
    })
    .track_focus(&setting.directory_focus)
}

fn format_row(
    setting: &mut LoggingSetting,
    values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let label = setting.text(cx, keys::logging_settings::FORMAT);
    let mut choices = div()
        .id(FORMAT_GROUP_ID)
        .flex()
        .gap(px(8.0))
        .w(px(FORMAT_WIDTH))
        .role(Role::Group)
        .aria_label(label.clone());
    for format in LogFormat::ALL {
        let selected = values.format == format;
        let id = format_selector(format);
        let selector = id.clone();
        let choice_label = setting.text(cx, format.label_key());
        choices = choices.child(
            button(
                id,
                choice_label.clone(),
                if selected {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                ButtonSize::Default,
                ButtonState {
                    disabled: setting.saving,
                    ..ButtonState::default()
                },
                setting.theme,
            )
            .debug_selector(move || selector.clone())
            .flex_1()
            .role(Role::Button)
            .aria_label(choice_label)
            .aria_selected(selected)
            .on_click(cx.listener(move |this, _, _, cx| this.set_format(format, cx)))
            .test_support(),
        );
    }
    settings_row(SettingsRowSpec {
        id: FORMAT_ROW_ID,
        title: label,
        description: Some(setting.text(cx, keys::logging_settings::FORMAT_DESC)),
        icon: None,
        action: None,
        body: Some(choices.into_any_element()),
        theme: setting.theme,
        typography,
    })
    .track_focus(&setting.format_focus)
}

/// The template field with the file name its current draft would produce.
fn name_row(
    setting: &mut LoggingSetting,
    values: &LoggingValues,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let draft = setting
        .inputs
        .as_ref()
        .map(|inputs| {
            inputs
                .input(LoggingField::NameTemplate)
                .read(cx)
                .value()
                .to_string()
        })
        .unwrap_or_else(|| values.name_template.clone());
    let hint = setting.text_argument(
        cx,
        keys::logging_settings::NAME_EXAMPLE,
        "name",
        ArgumentValue::Text(&template_example(&draft)),
    );
    field_row(
        setting,
        FieldSpec {
            row_id: NAME_ROW_ID,
            field: LoggingField::NameTemplate,
            title: keys::logging_settings::NAME_TEMPLATE,
            description: keys::logging_settings::NAME_TEMPLATE_DESC,
            unit: None,
            hint: Some(hint),
            focus: setting.name_focus.clone(),
        },
        typography,
        cx,
    )
}

/// One text field row that commits on Enter or blur.
pub(super) struct FieldSpec {
    row_id: &'static str,
    field: LoggingField,
    title: TranslationKey,
    description: TranslationKey,
    unit: Option<String>,
    hint: Option<String>,
    focus: FocusHandle,
}

fn field_row(
    setting: &mut LoggingSetting,
    spec: FieldSpec,
    typography: UiTypography,
    cx: &mut Context<LoggingSetting>,
) -> Stateful<Div> {
    let FieldSpec {
        row_id,
        field,
        title,
        description,
        unit,
        hint,
        focus,
    } = spec;
    let colors = setting.theme.colors;
    let (label_size, label_line) = typography.xs();
    let error = setting.field_errors[field.index()].clone();
    let input_view = setting.inputs.as_ref().map(|inputs| {
        let id = field.input_id();
        input(
            inputs.input(field),
            InputOptions {
                disabled: setting.saving,
                theme: Some(setting.theme),
                size: Size::Small,
                height: FIELD_HEIGHT,
                ..InputOptions::default()
            },
        )
        .id(id)
        .debug_selector(move || id.to_string())
        .test_support()
    });
    let mut body = div().flex().flex_wrap().items_center().gap(px(8.0));
    if let Some(input_view) = input_view {
        body = body.child(div().min_w(px(0.0)).flex_1().child(input_view));
    }
    if let Some(unit) = unit {
        body = body.child(
            div()
                .flex_none()
                .text_size(label_size)
                .line_height(label_line)
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(unit),
        );
    }
    let mut column = div().flex().flex_col().gap(px(6.0)).child(body);
    if let Some(error) = error {
        let id = field.error_id();
        column = column.child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .text_size(label_size)
                .line_height(label_line)
                .role(Role::Alert)
                .text_color(hsla(colors.destructive, 1.0))
                .child(error),
        );
    } else if let Some(hint) = hint {
        column = column.child(
            div()
                .text_size(label_size)
                .line_height(label_line)
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(hint),
        );
    }
    settings_row(SettingsRowSpec {
        id: row_id,
        title: setting.text(cx, title),
        description: Some(setting.text(cx, description)),
        icon: None,
        action: None,
        body: Some(column.into_any_element()),
        theme: setting.theme,
        typography,
    })
    .track_focus(&focus)
}
