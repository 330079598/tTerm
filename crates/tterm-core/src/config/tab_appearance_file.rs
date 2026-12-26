//! Persists a Tab Appearance edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. The nested `tab_icons` and `tab_agent_indicator` objects are
//! merged field by field for the same reason: turning icons off keeps the icon
//! choices saved inside them, and choosing one shell's icon keeps the other
//! shells'. A damaged file is never overwritten with defaults.

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::TAB_STANDARD_WIDTH_RANGE;
use super::paths::ensure_config_dir;
use super::tab_agent_indicator::TabAgentIndicatorConfig;
use super::tab_icons::TabIconStyle;
use super::titlebar_buttons::{TitleBarButtonEntry, normalize_titlebar_buttons};

mod tab_agent_indicator;
mod tab_icons;
#[cfg(test)]
mod tests;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields of the nested `tab_icons` object, kept as raw JSON so the shell
/// icon choices and any future key survive an edit of whether icons show.
type TabIconFields = IndexMap<String, Box<RawValue>>;

/// The fields of the nested `tab_agent_indicator` object, kept as raw JSON so
/// a key this version does not own survives an edit of the styles it knows.
type AgentIndicatorFields = IndexMap<String, Box<RawValue>>;

/// The fields the Tab Appearance settings edit, with `None` for a field the
/// edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabAppearanceEdit {
    /// How wide a tab is: `"adaptive"` for one that follows its own title, or
    /// `"standard"` for the width every tab shares.
    pub tab_width_mode: Option<String>,
    /// The width every tab shares in standard mode, in pixels; a value outside
    /// [`TAB_STANDARD_WIDTH_RANGE`] is clamped into it.
    pub tab_standard_width: Option<u16>,
    /// Whether a tab shows its full title and connection in a tooltip while the
    /// pointer rests on it.
    pub tab_hover_tooltip: Option<bool>,
    /// Whether the active tab shows the horizontal indicator bar along its top
    /// edge.
    pub tab_active_indicator: Option<bool>,
    /// Visual style for tabs in the title bar: `"cards"` or `"floating"`.
    pub tab_style: Option<String>,
    /// Whether a tab shows its shell's or host's icon in front of its title.
    pub tab_icons_enabled: Option<bool>,
    /// Whether a tab shows the logo of the AI agent running in it, in place of
    /// its shell's or host's icon.
    pub tab_icons_agents: Option<bool>,
    /// The look chosen for a shell, by its name. `Some` sets or normalizes that
    /// shell's entry, and `None` forgets it; a chosen look that is empty or
    /// invalid after normalization forgets the entry too.
    pub tab_icons_shells: Option<BTreeMap<String, Option<TabIconStyle>>>,
    /// How a tab shows an AI agent at work in it or waiting for the user.
    pub tab_agent_indicator: Option<TabAgentIndicatorConfig>,
    /// Which title bar buttons show, their zone and their order.
    pub titlebar_buttons: Option<Vec<TitleBarButtonEntry>>,
}

impl TabAppearanceEdit {
    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// The width mode and the shell choices are checked before any field is
    /// applied, so a refused edit cannot leave a half-applied one.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        let width_mode = self
            .tab_width_mode
            .as_deref()
            .map(normalize_tab_width_mode)
            .transpose()?;
        let tab_style = self
            .tab_style
            .as_deref()
            .map(normalize_tab_style)
            .transpose()?;
        let shells = tab_icons::checked_choices(self.tab_icons_shells.as_ref())?;
        let indicator = self
            .tab_agent_indicator
            .as_ref()
            .map(tab_agent_indicator::normalized)
            .transpose()?;
        if let Some(mode) = width_mode {
            config.tab_width_mode = mode.to_owned();
        }
        if let Some(width) = self.tab_standard_width {
            config.tab_standard_width = clamp_tab_standard_width(width);
        }
        if let Some(hover_tooltip) = self.tab_hover_tooltip {
            config.tab_hover_tooltip = hover_tooltip;
        }
        if let Some(active_indicator) = self.tab_active_indicator {
            config.tab_active_indicator = active_indicator;
        }
        if let Some(style) = tab_style {
            config.tab_style = style.to_owned();
        }
        tab_icons::apply_to_config(
            config,
            self.tab_icons_enabled,
            self.tab_icons_agents,
            &shells,
        );
        if let Some(indicator) = indicator {
            config.tab_agent_indicator = tab_agent_indicator::stored(&indicator)?;
        }
        if let Some(buttons) = &self.titlebar_buttons {
            config.titlebar_buttons = normalize_titlebar_buttons(Some(buttons));
        }
        Ok(())
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field, top-level or nested, as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        let width_mode = self
            .tab_width_mode
            .as_deref()
            .map(normalize_tab_width_mode)
            .transpose()?;
        let tab_style = self
            .tab_style
            .as_deref()
            .map(normalize_tab_style)
            .transpose()?;
        if let Some(mode) = width_mode {
            insert(fields, "tab_width_mode", mode)?;
        }
        if let Some(width) = self.tab_standard_width {
            insert(
                fields,
                "tab_standard_width",
                &clamp_tab_standard_width(width),
            )?;
        }
        if let Some(hover_tooltip) = self.tab_hover_tooltip {
            insert(fields, "tab_hover_tooltip", &hover_tooltip)?;
        }
        if let Some(active_indicator) = self.tab_active_indicator {
            insert(fields, "tab_active_indicator", &active_indicator)?;
        }
        if let Some(style) = tab_style {
            insert(fields, "tab_style", style)?;
        }
        let shells = tab_icons::checked_choices(self.tab_icons_shells.as_ref())?;
        tab_icons::write_fields(fields, self, &shells)?;
        if let Some(indicator) = &self.tab_agent_indicator {
            let indicator = tab_agent_indicator::normalized(indicator)?;
            tab_agent_indicator::write_fields(fields, &indicator)?;
        }
        if let Some(buttons) = &self.titlebar_buttons {
            let normalized = normalize_titlebar_buttons(Some(buttons));
            insert(fields, "titlebar_buttons", &normalized)?;
        }
        Ok(())
    }
}

/// Updates the Tab Appearance settings in the shared file format, or creates a
/// complete first config.
pub fn save_tab_appearance(edit: &TabAppearanceEdit) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Tab Appearance settings in the `config.json` of `config_dir`,
/// or creates a complete first config there.
pub fn save_tab_appearance_in(config_dir: &Path, edit: &TabAppearanceEdit) -> Result<(), String> {
    save_at(&config_dir.join("config.json"), edit)
}

fn save_at(path: &Path, edit: &TabAppearanceEdit) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            edit.apply_to_config(&mut config)?;
            return super::compatible_file::save_at(path, &config);
        }
        Err(error) => {
            return Err(format!(
                "Cannot read settings at '{}': {error}",
                path.display()
            ));
        }
    };
    serde_json::from_str::<AppConfig>(&previous).map_err(|error| {
        format!(
            "Repair the settings at '{}' before saving: {error}",
            path.display()
        )
    })?;
    let mut fields: Fields = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    edit.write_fields(&mut fields)?;
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    serde_json::from_slice::<AppConfig>(&bytes).map_err(|error| {
        format!(
            "The edited settings for '{}' are not valid: {error}",
            path.display()
        )
    })?;
    atomic_write(path, bytes)
}

/// Stores `value` as the JSON for `field`, leaving every other field as it was.
fn insert<T>(fields: &mut Fields, field: &str, value: &T) -> Result<(), String>
where
    T: Serialize + ?Sized,
{
    let raw = to_raw_value(value).map_err(|error| error.to_string())?;
    fields.insert(field.to_owned(), raw);
    Ok(())
}

/// The stored width mode for `value`, or an error naming the two choices.
fn normalize_tab_width_mode(value: &str) -> Result<&'static str, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "adaptive" => Ok("adaptive"),
        "standard" => Ok("standard"),
        _ => Err(format!(
            "The tab width mode '{value}' is not 'adaptive' or 'standard'; choose one of them."
        )),
    }
}

/// The stored tab style for `value`, or an error naming the two choices.
fn normalize_tab_style(value: &str) -> Result<&'static str, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "cards" => Ok("cards"),
        "floating" => Ok("floating"),
        _ => Err(format!(
            "The tab style '{value}' is not 'cards' or 'floating'; choose one of them."
        )),
    }
}

/// `width` limited to the widths the settings page accepts.
fn clamp_tab_standard_width(width: u16) -> u16 {
    width.clamp(
        *TAB_STANDARD_WIDTH_RANGE.start(),
        *TAB_STANDARD_WIDTH_RANGE.end(),
    )
}
