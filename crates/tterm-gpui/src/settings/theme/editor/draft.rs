//! The values the theme editor starts from and the rows it paints.
//!
//! [`EditorDraft`] mirrors how the reference editor initializes: an edit opens
//! on the saved theme, with a preset's own localized name and description
//! until it has an override, and a create opens on a copy of a base theme
//! whose name and description say what it was built from.
//!
//! [`EditorLabels`] translates every row label once, when the editor opens,
//! and [`ui_field_props`] and [`terminal_field_props`] turn a row's labels and the
//! current draft into the props its [`ColorPicker`](super::color_picker::ColorPicker)
//! paints.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::theme::custom::merge_preset_theme_with_override;
use tterm_core::theme::definitions::{get_preset_theme, resolve_theme_definition};
use tterm_core::theme::types::{CustomTheme, PRESET_THEME_IDS, Theme as ThemeDefinition};
use tterm_core::theme::utils::create_custom_theme_from_preset;
use tterm_terminal::theme::{PaletteText, ThemeColors};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::fields::{
    ALL_TERMINAL_FIELDS, ALL_UI_FIELDS, PALETTE_PLACEHOLDER, TerminalColorField, UiColorField,
};
use super::{terminal_field_selector, ui_field_selector};
use crate::locale::Locale;
use crate::settings::theme::color_picker::{
    ColorPickerLabels, ColorPickerProps, ColorValueMode, suggestions_for,
};

/// The values the editor starts from, per mode.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EditorDraft {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) colors: ThemeColors,
    pub(super) terminal: PaletteText,
}

impl EditorDraft {
    /// The draft an edit of `theme_id` starts from.
    ///
    /// A preset keeps its localized name and description until it has an
    /// override, and a saved override's values win over the built-in ones,
    /// like `getTheme` merges them in the reference client.
    pub(super) fn edit(theme_id: &str, custom_themes: &[CustomTheme], locale: &Locale) -> Self {
        if PRESET_THEME_IDS.contains(&theme_id) {
            let saved = custom_themes.iter().find(|theme| theme.id == theme_id);
            if let Some(merged) = get_preset_theme(theme_id)
                .map(|preset| merge_preset_theme_with_override(preset, saved))
            {
                let name = saved.map_or_else(
                    || text(locale, super::super::name_key(theme_id)),
                    |theme| theme.name.clone(),
                );
                let description = saved
                    .and_then(|theme| theme.description.as_str())
                    .filter(|text| !text.is_empty())
                    .map_or_else(
                        || text(locale, super::super::description_key(theme_id)),
                        str::to_string,
                    );
                return Self {
                    name,
                    description,
                    colors: merged.colors,
                    terminal: merged.terminal,
                };
            }
        }
        let definition = resolve_theme_definition(theme_id, custom_themes);
        let (name, description) = match &definition {
            ThemeDefinition::Custom(theme) => (
                theme.name.clone(),
                theme.description.as_str().unwrap_or_default().to_string(),
            ),
            ThemeDefinition::Preset(preset) => (
                preset.name.clone(),
                preset.description.as_str().unwrap_or_default().to_string(),
            ),
            ThemeDefinition::Catalog(theme) => (theme.name.clone(), String::new()),
        };
        Self {
            name,
            description,
            colors: definition.colors().clone(),
            terminal: definition.terminal().clone(),
        }
    }

    /// The draft a new theme based on `base_theme_id` starts from, with the
    /// reference's "Custom {base}" name and "Based on {base}" description.
    pub(super) fn create(base_theme_id: Option<&str>, locale: &Locale) -> Self {
        let base = base_theme_id.unwrap_or("default");
        let base_name = if PRESET_THEME_IDS.contains(&base) {
            text(locale, super::super::name_key(base))
        } else {
            base.to_string()
        };
        let name = translated(
            locale,
            TranslationRequest::new(keys::theme_editor::THEME_EDITOR_DEFAULT_CUSTOM_NAME)
                .arguments(&[("name", ArgumentValue::Text(&base_name))]),
        );
        let description = translated(
            locale,
            TranslationRequest::new(keys::theme_editor::THEME_EDITOR_DEFAULT_CUSTOM_DESCRIPTION)
                .arguments(&[("name", ArgumentValue::Text(&base_name))]),
        );
        let theme = create_custom_theme_from_preset(base, &name, Some(&description), 0);
        Self {
            name,
            description,
            colors: theme.colors,
            terminal: theme.terminal,
        }
    }
}

/// The labels one colour row paints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FieldLabels {
    pub(super) label: String,
    pub(super) description: Option<String>,
    pub(super) picker: ColorPickerLabels,
}

/// Every label the rows show, translated once when the editor opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct EditorLabels {
    pub(super) ui: Vec<FieldLabels>,
    pub(super) terminal: Vec<FieldLabels>,
}

impl EditorLabels {
    pub(super) fn build(locale: &Locale) -> Self {
        Self {
            ui: ALL_UI_FIELDS
                .iter()
                .map(|field| {
                    let label = text(locale, field.label());
                    FieldLabels {
                        picker: picker_labels(locale, &label),
                        description: Some(text(locale, field.description())),
                        label,
                    }
                })
                .collect(),
            terminal: ALL_TERMINAL_FIELDS
                .iter()
                .map(|field| {
                    let label = text(locale, field.label());
                    FieldLabels {
                        picker: picker_labels(locale, &label),
                        description: None,
                        label,
                    }
                })
                .collect(),
        }
    }
}

/// The palette and the disabled flag a row paints with.
pub(super) struct FieldContext<'a> {
    pub(super) theme: Theme,
    pub(super) typography: UiTypography,
    pub(super) colors: &'a ThemeColors,
    pub(super) terminal: &'a PaletteText,
    pub(super) disabled: bool,
}

/// The props of one interface colour row.
pub(super) fn ui_field_props(
    labels: &FieldLabels,
    field: UiColorField,
    context: &FieldContext<'_>,
) -> ColorPickerProps {
    ColorPickerProps {
        id: ui_field_selector(field),
        label: labels.label.clone(),
        token: Some(format!("--{}", field.token())),
        description: labels.description.clone(),
        placeholder: "0 0% 0%".to_string(),
        mode: ColorValueMode::UiHsl,
        labels: labels.picker.clone(),
        suggestions: suggestions_for(ColorValueMode::UiHsl, context.colors, context.terminal),
        theme: context.theme,
        typography: context.typography,
        disabled: context.disabled,
    }
}

/// The props of one palette colour row.
pub(super) fn terminal_field_props(
    labels: &FieldLabels,
    field: TerminalColorField,
    context: &FieldContext<'_>,
) -> ColorPickerProps {
    ColorPickerProps {
        id: terminal_field_selector(field),
        label: labels.label.clone(),
        token: None,
        description: labels.description.clone(),
        placeholder: PALETTE_PLACEHOLDER.to_string(),
        mode: ColorValueMode::TininalHex,
        labels: labels.picker.clone(),
        suggestions: suggestions_for(ColorValueMode::TininalHex, context.colors, context.terminal),
        theme: context.theme,
        typography: context.typography,
        disabled: context.disabled,
    }
}

/// The labels one row's picker paints.
fn picker_labels(locale: &Locale, label: &str) -> ColorPickerLabels {
    ColorPickerLabels {
        open: translated(
            locale,
            TranslationRequest::new(keys::theme_editor::THEME_EDITOR_COLOR_PICKER_OPEN)
                .arguments(&[("label", ArgumentValue::Text(label))]),
        ),
        hue: text(locale, keys::theme_editor::THEME_EDITOR_COLOR_PICKER_HUE),
        saturation: text(
            locale,
            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_SATURATION,
        ),
        lightness: text(
            locale,
            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_LIGHTNESS,
        ),
        theme_colors: text(
            locale,
            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_THEME_COLORS,
        ),
        text_on_color: text(
            locale,
            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_TEXT_ON_COLOR,
        ),
        done: text(locale, keys::theme_editor::THEME_EDITOR_COLOR_PICKER_DONE),
        cancel: text(locale, keys::COMMON_CANCEL),
    }
}

pub(super) fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a theme editor label: {error}");
        key.as_str().to_string()
    })
}

pub(super) fn translated(locale: &Locale, request: TranslationRequest<'_>) -> String {
    let key = request.key;
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a theme editor label: {error}");
        key.as_str().to_string()
    })
}
