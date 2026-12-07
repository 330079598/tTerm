//! The typed custom-theme service.
//!
//! The database keeps one JSON object per theme. This module turns those rows
//! into [`CustomTheme`] values and offers the transitions the theme editor
//! needs, as pure functions, so the same rules apply without a window. A
//! preset keeps its id when the user edits it: its saved object becomes an
//! override and resolution merges it over the built-in values.

use std::collections::HashSet;

use serde_json::Value;
use tterm_terminal::theme::{OptionalText, PaletteText, ThemeColors};

use crate::config::theme_file::ThemeSettings;
use crate::theme::catalog::load_theme_catalog;
use crate::theme::custom::normalize_custom_themes;
use crate::theme::definitions::{get_preset_theme, resolve_theme_definition};
use crate::theme::types::{CatalogTheme, CustomTheme, NewCustomTheme, PresetTheme};

/// The values an editor sends when it changes a theme. A missing field keeps
/// the value the theme already carries, like a spread of `Partial<CustomTheme>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CustomThemeUpdates {
    /// The new display name.
    pub name: Option<String>,
    /// The new one-line description.
    pub description: Option<OptionalText>,
    /// The new interface colors.
    pub colors: Option<ThemeColors>,
    /// The new terminal palette.
    pub terminal: Option<PaletteText>,
    /// The new base theme.
    pub base_theme: Option<OptionalText>,
}

/// What deleting a theme leaves behind.
#[derive(Clone, Debug, PartialEq)]
pub struct DeletedCustomTheme {
    /// The remaining themes, in display order.
    pub themes: Vec<CustomTheme>,
    /// The theme fields with every reference to the deleted id replaced.
    pub settings: ThemeSettings,
    /// The starred ids without the deleted id.
    pub favorite_themes: Vec<String>,
}

/// The saved custom themes, in display order, with the defaults a stored
/// object may leave out filled in.
pub fn load_custom_themes_blocking(legacy: Option<Vec<Value>>) -> Result<Vec<CustomTheme>, String> {
    let themes = crate::themes::load_blocking(legacy)?;
    Ok(normalize_custom_themes(&themes, now_millis()))
}

/// The saved custom themes, in display order.
pub async fn load_custom_themes(legacy: Option<Vec<Value>>) -> Result<Vec<CustomTheme>, String> {
    crate::core::blocking::run_blocking(move || load_custom_themes_blocking(legacy)).await
}

/// Replaces every saved custom theme.
pub fn save_custom_themes_blocking(themes: &[CustomTheme]) -> Result<(), String> {
    let values = themes
        .iter()
        .map(|theme| {
            serde_json::to_value(theme)
                .map_err(|error| format!("Failed to encode theme '{}': {error}", theme.id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    crate::themes::save_blocking(values)
}

/// Replaces every saved custom theme.
pub async fn save_custom_themes(themes: Vec<CustomTheme>) -> Result<(), String> {
    crate::core::blocking::run_blocking(move || save_custom_themes_blocking(&themes)).await
}

/// Builds one custom theme from an unsaved preset, assigning it a new id.
///
/// The id keeps the `custom-{milliseconds}-{suffix}` shape the frontend
/// creates and does not repeat an id in `existing`.
pub fn create_custom_theme(
    existing: &[CustomTheme],
    theme: NewCustomTheme,
    now: i64,
) -> CustomTheme {
    let mut used = used_ids(existing);
    theme.with_id(new_theme_id(now, &mut used))
}

/// Builds the custom themes from unsaved presets, assigning each a new id.
///
/// The ids keep the `custom-{milliseconds}-{suffix}` shape the frontend
/// creates, and are checked against `existing` and each other so a batch made
/// in the same millisecond still gets distinct ids.
pub fn create_custom_themes(
    existing: &[CustomTheme],
    themes: Vec<NewCustomTheme>,
    now: i64,
) -> Vec<CustomTheme> {
    let mut used = used_ids(existing);
    themes
        .into_iter()
        .map(|theme| theme.with_id(new_theme_id(now, &mut used)))
        .collect()
}

/// Applies `updates` to a custom theme or to the override of a preset.
///
/// An existing theme keeps its id, creation time and the fields the update
/// leaves out. A preset id that has no override yet creates one from the
/// preset's values, so the saved object is a complete theme. An id that is
/// neither returns `None` and leaves the list untouched.
pub fn upsert_custom_or_preset_override(
    themes: &[CustomTheme],
    theme_id: &str,
    updates: CustomThemeUpdates,
    now: i64,
) -> Option<Vec<CustomTheme>> {
    if themes.iter().any(|theme| theme.id == theme_id) {
        return Some(
            themes
                .iter()
                .map(|theme| {
                    if theme.id == theme_id {
                        apply_updates(theme, &updates, now)
                    } else {
                        theme.clone()
                    }
                })
                .collect(),
        );
    }
    let preset = get_preset_theme(theme_id)?;
    let mut next = themes.to_vec();
    next.push(preset_override(preset, &updates, now));
    Some(next)
}

/// Deletes a theme and moves every setting that named it to a built-in one.
///
/// The single theme slot falls back to `default`, the light slot to `light`
/// and the dark slot to `default`, matching the reference client. The starred
/// list drops the id and keeps its remaining order.
pub fn delete_custom_theme_and_fallback_config(
    themes: &[CustomTheme],
    theme_id: &str,
    settings: &ThemeSettings,
    favorite_themes: &[String],
) -> DeletedCustomTheme {
    let mut settings = settings.clone();
    if settings.theme == theme_id {
        settings.theme = "default".to_string();
    }
    if settings.theme_light == theme_id {
        settings.theme_light = "light".to_string();
    }
    if settings.theme_dark == theme_id {
        settings.theme_dark = "default".to_string();
    }
    DeletedCustomTheme {
        themes: without_theme(themes, theme_id),
        settings,
        favorite_themes: favorite_themes
            .iter()
            .filter(|id| id.as_str() != theme_id)
            .cloned()
            .collect(),
    }
}

/// Removes a preset override so the built-in values show again. Other themes
/// keep their order; removing an id that has no override changes nothing.
pub fn reset_preset_theme(themes: &[CustomTheme], theme_id: &str) -> Vec<CustomTheme> {
    without_theme(themes, theme_id)
}

/// Appends a copy of a theme.
///
/// A custom or preset theme keeps the colors, description and base theme it
/// already has. A library theme is copied from the colors the bundled catalog
/// derives, and an unknown id copies the default colors while keeping the id
/// as its base, like the reference client. The copy always gets a fresh id.
pub fn duplicate_theme(
    themes: &[CustomTheme],
    source_id: &str,
    new_name: &str,
    now: i64,
) -> Vec<CustomTheme> {
    let copy = duplicate_source(themes, source_id, new_name, now);
    let mut next = themes.to_vec();
    next.push(copy.with_id(new_theme_id(now, &mut used_ids(themes))));
    next
}

fn duplicate_source(
    themes: &[CustomTheme],
    source_id: &str,
    new_name: &str,
    now: i64,
) -> NewCustomTheme {
    if let Some(catalog) = catalog_theme(source_id) {
        return copy_of(
            new_name,
            format!("Based on {}", catalog.name),
            catalog.colors().clone(),
            catalog.terminal().clone(),
            source_id,
            now,
        );
    }
    if let Some(source) = themes.iter().find(|theme| theme.id == source_id) {
        return NewCustomTheme {
            name: new_name.to_string(),
            description: source.description.clone(),
            colors: source.colors.clone(),
            terminal: source.terminal.clone(),
            base_theme: source.base_theme.clone(),
            is_custom: true,
            created_at: now,
            updated_at: now,
        };
    }
    let base = resolve_theme_definition(source_id, themes);
    copy_of(
        new_name,
        format!("Based on {source_id}"),
        base.colors().clone(),
        base.terminal().clone(),
        source_id,
        now,
    )
}

fn copy_of(
    name: &str,
    description: String,
    colors: ThemeColors,
    terminal: PaletteText,
    base_id: &str,
    now: i64,
) -> NewCustomTheme {
    NewCustomTheme {
        name: name.to_string(),
        description: OptionalText::Value(description),
        colors,
        terminal,
        base_theme: OptionalText::Value(base_id.to_string()),
        is_custom: true,
        created_at: now,
        updated_at: now,
    }
}

fn preset_override(preset: &PresetTheme, updates: &CustomThemeUpdates, now: i64) -> CustomTheme {
    let description = updates
        .description
        .clone()
        .unwrap_or_else(|| preset.description.clone());
    let colors = updates
        .colors
        .clone()
        .unwrap_or_else(|| preset.colors.clone());
    let terminal = updates
        .terminal
        .clone()
        .unwrap_or_else(|| preset.terminal.clone());
    // Normalizing the object gives the override the same property order and
    // validation as a theme read back from the database.
    let mut object = serde_json::Map::new();
    object.insert("id".to_string(), Value::String(preset.id.clone()));
    object.insert(
        "name".to_string(),
        Value::String(updates.name.clone().unwrap_or_else(|| preset.name.clone())),
    );
    if !description.is_missing() {
        object.insert(
            "description".to_string(),
            serde_json::to_value(&description).unwrap_or(Value::Null),
        );
    }
    object.insert(
        "colors".to_string(),
        serde_json::to_value(&colors).unwrap_or(Value::Null),
    );
    object.insert(
        "terminal".to_string(),
        serde_json::to_value(&terminal).unwrap_or(Value::Null),
    );
    object.insert("baseTheme".to_string(), Value::String(preset.id.clone()));
    object.insert("isCustom".to_string(), Value::Bool(true));
    object.insert("createdAt".to_string(), Value::from(now));
    object.insert("updatedAt".to_string(), Value::from(now));
    let mut normalized = normalize_custom_themes(&[Value::Object(object)], now);
    normalized.pop().unwrap_or_else(|| {
        // `normalizeCustomTheme` accepts this object because every required
        // field is a string; the fallback still yields a usable override.
        CustomTheme::from_preset(
            NewCustomTheme {
                name: updates.name.clone().unwrap_or_else(|| preset.name.clone()),
                description,
                colors,
                terminal,
                base_theme: OptionalText::Value(preset.id.clone()),
                is_custom: true,
                created_at: now,
                updated_at: now,
            },
            preset.id.clone(),
        )
    })
}

fn apply_updates(theme: &CustomTheme, updates: &CustomThemeUpdates, now: i64) -> CustomTheme {
    let mut updated = theme.clone();
    if let Some(name) = &updates.name {
        updated.name = name.clone();
    }
    if let Some(description) = &updates.description {
        updated.description = description.clone();
    }
    if let Some(colors) = &updates.colors {
        updated.set_colors(colors.clone());
    }
    if let Some(terminal) = &updates.terminal {
        updated.set_terminal(terminal.clone());
    }
    if let Some(base_theme) = &updates.base_theme {
        updated.base_theme = base_theme.clone();
    }
    updated.updated_at = Value::from(now);
    updated
}

fn without_theme(themes: &[CustomTheme], theme_id: &str) -> Vec<CustomTheme> {
    themes
        .iter()
        .filter(|theme| theme.id != theme_id)
        .cloned()
        .collect()
}

fn catalog_theme(theme_id: &str) -> Option<&'static CatalogTheme> {
    load_theme_catalog()
        .ok()?
        .iter()
        .find(|theme| theme.id == theme_id)
}

fn used_ids(themes: &[CustomTheme]) -> HashSet<String> {
    themes.iter().map(|theme| theme.id.clone()).collect()
}

fn new_theme_id(now: i64, used: &mut HashSet<String>) -> String {
    loop {
        let id = format!("custom-{now}-{}", random_suffix());
        if used.insert(id.clone()) {
            return id;
        }
    }
}

/// Nine lowercase letters and digits, the shape `Math.random().toString(36)`
/// gives the frontend when it cuts the first nine characters after the point.
fn random_suffix() -> String {
    const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let source = uuid::Uuid::new_v4().simple().to_string();
    let mut suffix = String::with_capacity(9);
    for byte in source.bytes().filter(|byte| byte.is_ascii_alphanumeric()) {
        if suffix.len() == 9 {
            break;
        }
        let index = usize::from(byte % 36);
        if let Some(character) = BASE36.get(index) {
            suffix.push(char::from(*character));
        }
    }
    while suffix.len() < 9 {
        suffix.push('0');
    }
    suffix
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
