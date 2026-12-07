//! Merges the tab icon settings a Tab Appearance edit sets into a
//! `config.json`, keeping the icon choices and future keys the file already
//! has.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde_json::value::RawValue;

use super::{Fields, TabAppearanceEdit, TabIconFields, insert};
use crate::config::AppConfig;
use crate::config::tab_icons::TabIconStyle;
use crate::workspace::tab_icons::{
    TabIconStyle as CheckedTabIconStyle, normalize_tab_icon_style, shell_key,
};

/// The fields of the nested `tab_icons.shells` object, kept as raw JSON so a
/// shell the edit does not name is written back exactly as the file has it.
type ShellFields = IndexMap<String, Box<RawValue>>;

/// The fields of one saved shell look, kept as raw JSON so a key this version
/// does not own survives an edit of the icon or the color beside it.
type StyleFields = IndexMap<String, Box<RawValue>>;

/// One shell's look as the file stores it, with the key trimmed and lowercased
/// and the style checked; `None` forgets the shell.
pub(super) struct ShellChoice {
    /// The shell the look belongs to, as [`shell_key`] spells it.
    pub(super) key: String,
    /// The checked look to store, or `None` to forget the shell.
    pub(super) style: Option<TabIconStyle>,
}

/// The edit's shell choices with their keys trimmed and lowercased and their
/// styles checked. A style whose icon and color are both invalid becomes
/// `None`, so it forgets the shell like an explicit `None`.
pub(super) fn checked_choices(
    shells: Option<&BTreeMap<String, Option<TabIconStyle>>>,
) -> Result<Vec<ShellChoice>, String> {
    let mut choices = Vec::new();
    for (key, style) in shells.into_iter().flatten() {
        let key = shell_key(Some(key));
        if key.is_empty() {
            continue;
        }
        let style = match style {
            Some(style) => checked_style(style)?,
            None => None,
        };
        choices.push(ShellChoice { key, style });
    }
    Ok(choices)
}

/// The stored form of `style` with its icon and color checked, or `None` when
/// neither choice is valid.
fn checked_style(style: &TabIconStyle) -> Result<Option<TabIconStyle>, String> {
    let raw = serde_json::to_value(style).map_err(|error| error.to_string())?;
    Ok(normalize_tab_icon_style(&raw).map(stored_style))
}

/// The config form of a checked style.
fn stored_style(style: CheckedTabIconStyle) -> TabIconStyle {
    TabIconStyle {
        icon: style.icon,
        color: style.color,
    }
}

/// Applies the tab icon fields this edit sets to `config`.
pub(super) fn apply_to_config(
    config: &mut AppConfig,
    enabled: Option<bool>,
    agents: Option<bool>,
    choices: &[ShellChoice],
) {
    if let Some(enabled) = enabled {
        config.tab_icons.enabled = enabled;
    }
    if let Some(agents) = agents {
        config.tab_icons.agents = agents;
    }
    for choice in choices {
        // An entry saved under another spelling of the same shell is the one
        // this choice replaces, so at most one entry is left per shell.
        config
            .tab_icons
            .shells
            .retain(|saved, _| shell_key(Some(saved)) != choice.key);
        if let Some(style) = &choice.style {
            config
                .tab_icons
                .shells
                .insert(choice.key.clone(), style.clone());
        }
    }
}

/// Merges the tab icon fields this edit sets into `fields`' nested `tab_icons`
/// object, adding that object when the file has none yet.
pub(super) fn write_fields(
    fields: &mut Fields,
    edit: &TabAppearanceEdit,
    choices: &[ShellChoice],
) -> Result<(), String> {
    if edit.tab_icons_enabled.is_none()
        && edit.tab_icons_agents.is_none()
        && edit.tab_icons_shells.is_none()
    {
        return Ok(());
    }
    let mut icons: TabIconFields = match fields.get("tab_icons") {
        Some(raw) => serde_json::from_str(raw.get())
            .map_err(|error| format!("The 'tab_icons' settings are not an object: {error}"))?,
        None => TabIconFields::new(),
    };
    if let Some(enabled) = edit.tab_icons_enabled {
        insert(&mut icons, "enabled", &enabled)?;
    }
    if let Some(agents) = edit.tab_icons_agents {
        insert(&mut icons, "agents", &agents)?;
    }
    if edit.tab_icons_shells.is_some() {
        write_shells(&mut icons, choices)?;
    }
    insert(fields, "tab_icons", &icons)
}

/// Merges `choices` into `icons`' nested `shells` object, keeping every shell
/// the edit does not name byte for byte.
fn write_shells(icons: &mut TabIconFields, choices: &[ShellChoice]) -> Result<(), String> {
    let mut shells: ShellFields = match icons.get("shells") {
        Some(raw) => serde_json::from_str(raw.get()).map_err(|error| {
            format!("The 'tab_icons.shells' settings are not an object: {error}")
        })?,
        None => ShellFields::new(),
    };
    for choice in choices {
        let previous = take_shell(&mut shells, &choice.key);
        if let Some(style) = &choice.style {
            write_style(&mut shells, &choice.key, style, previous)?;
        }
    }
    insert(icons, "shells", &shells)
}

/// Removes every entry for `key`, whichever spelling it was saved under, and
/// returns the look of the last one so the keys beside its icon survive.
fn take_shell(shells: &mut ShellFields, key: &str) -> Option<Box<RawValue>> {
    let mut previous = None;
    shells.retain(|saved, raw| {
        if shell_key(Some(saved)) == key {
            previous = Some(raw.clone());
            false
        } else {
            true
        }
    });
    previous
}

/// Stores `style` as the look of `key`, keeping any key inside the shell's
/// saved look that this version does not own.
fn write_style(
    shells: &mut ShellFields,
    key: &str,
    style: &TabIconStyle,
    previous: Option<Box<RawValue>>,
) -> Result<(), String> {
    let mut saved: StyleFields = match previous {
        Some(raw) => serde_json::from_str(raw.get())
            .map_err(|error| format!("The '{key}' tab icon is not an object: {error}"))?,
        None => StyleFields::new(),
    };
    match &style.icon {
        Some(icon) => insert(&mut saved, "icon", icon)?,
        None => {
            saved.shift_remove("icon");
        }
    }
    match &style.color {
        Some(color) => insert(&mut saved, "color", color)?,
        None => {
            saved.shift_remove("color");
        }
    }
    insert(shells, key, &saved)
}
