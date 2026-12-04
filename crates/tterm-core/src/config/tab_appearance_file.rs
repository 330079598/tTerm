//! Persists a Tab Appearance edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. The nested `tab_icons` object is merged field by field for the same
//! reason: turning icons off keeps the icon choices saved inside it. A damaged
//! file is never overwritten with defaults.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::TAB_STANDARD_WIDTH_RANGE;
use super::paths::ensure_config_dir;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields of the nested `tab_icons` object, kept as raw JSON so the shell
/// icon choices and any future key survive an edit of whether icons show.
type TabIconFields = IndexMap<String, Box<RawValue>>;

/// The fields the Tab Appearance settings edit, with `None` for a field the
/// edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabAppearanceEdit {
    /// How wide a tab is: `"adaptive"` for one that follows its own title, or
    /// `"standard"` for the width every tab shares.
    pub tab_width_mode: Option<String>,
    /// The width every tab shares in standard mode, in pixels; a value outside
    /// [`TAB_STANDARD_WIDTH_RANGE`] is clamped into it.
    pub tab_standard_width: Option<u16>,
    /// Whether a tab shows its shell's or host's icon in front of its title.
    pub tab_icons_enabled: Option<bool>,
}

impl TabAppearanceEdit {
    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// The width mode is checked before any field is applied, so a refused mode
    /// cannot leave a half-applied edit.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        let width_mode = self
            .tab_width_mode
            .as_deref()
            .map(normalize_tab_width_mode)
            .transpose()?;
        if let Some(mode) = width_mode {
            config.tab_width_mode = mode.to_owned();
        }
        if let Some(width) = self.tab_standard_width {
            config.tab_standard_width = clamp_tab_standard_width(width);
        }
        if let Some(enabled) = self.tab_icons_enabled {
            config.tab_icons.enabled = enabled;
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
        if let Some(enabled) = self.tab_icons_enabled {
            write_tab_icons_enabled(fields, enabled)?;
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

/// Sets whether tabs show icons inside `fields`' nested `tab_icons` object,
/// adding that object when the file has none yet.
fn write_tab_icons_enabled(fields: &mut Fields, enabled: bool) -> Result<(), String> {
    let mut icons: TabIconFields = match fields.get("tab_icons") {
        Some(raw) => serde_json::from_str(raw.get())
            .map_err(|error| format!("The 'tab_icons' settings are not an object: {error}"))?,
        None => TabIconFields::new(),
    };
    insert(&mut icons, "enabled", &enabled)?;
    insert(fields, "tab_icons", &icons)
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

/// `width` limited to the widths the settings page accepts.
fn clamp_tab_standard_width(width: u16) -> u16 {
    width.clamp(
        *TAB_STANDARD_WIDTH_RANGE.start(),
        *TAB_STANDARD_WIDTH_RANGE.end(),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::config::tab_icons::{TabIconConfig, TabIconStyle};

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
    }

    fn seeded(config: &AppConfig) -> (PathBuf, String) {
        let path = temp_path();
        let content = serde_json::to_string_pretty(config).expect("config serializes");
        fs::write(&path, &content).expect("seed config");
        (path, content)
    }

    fn all_fields() -> TabAppearanceEdit {
        TabAppearanceEdit {
            tab_width_mode: Some("standard".to_string()),
            tab_standard_width: Some(180),
            tab_icons_enabled: Some(false),
        }
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        save_at(&path, &all_fields()).expect("first save");

        let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
            .expect("parse config fields");
        assert_eq!(fields["tab_width_mode"].get(), r#""standard""#);
        assert_eq!(fields["tab_standard_width"].get(), "180");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.tab_width_mode, "standard");
        assert_eq!(reloaded.tab_standard_width, 180);
        assert!(!reloaded.tab_icons.enabled);
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn saving_in_a_config_directory_writes_its_config_file() {
        let dir = std::env::temp_dir().join(format!("config-{}", uuid::Uuid::new_v4()));

        save_tab_appearance_in(&dir, &all_fields()).expect("save in directory");

        let reloaded =
            crate::config::load_config_at(&dir.join("config.json")).expect("reload config");
        assert_eq!(reloaded.tab_width_mode, "standard");
        assert_eq!(reloaded.tab_standard_width, 180);
        assert!(!reloaded.tab_icons.enabled);
        fs::remove_dir_all(dir).expect("remove config directory");
    }

    #[test]
    fn saving_keeps_unrelated_unknown_and_nested_settings() {
        let mut shells = BTreeMap::new();
        shells.insert(
            "pwsh".to_string(),
            TabIconStyle {
                icon: Some("python".to_string()),
                color: Some("#123456".to_string()),
            },
        );
        shells.insert(
            "git bash".to_string(),
            TabIconStyle {
                icon: Some("git".to_string()),
                color: None,
            },
        );
        let (path, content) = seeded(&AppConfig {
            font_size: 23,
            tab_icons: TabIconConfig {
                enabled: true,
                agents: true,
                shells,
            },
            ..AppConfig::default()
        });
        let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
        let seeded_fields: Fields = serde_json::from_str(&content).expect("parse seeded fields");
        let seeded_icons: TabIconFields =
            serde_json::from_str(seeded_fields["tab_icons"].get()).expect("parse seeded tab icons");
        let shells = seeded_icons["shells"].get().to_owned();
        let extended = content
            .replacen('{', &format!(r#"{{"future":{raw},"#), 1)
            .replacen(
                "\"tab_icons\": {",
                "\"tab_icons\": {\"future\":1.2300e+05,",
                1,
            );
        fs::write(&path, &extended).expect("extend config");

        save_at(&path, &all_fields()).expect("tab appearance save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let icons: TabIconFields =
            serde_json::from_str(fields["tab_icons"].get()).expect("parse tab icons");
        assert_eq!(icons["shells"].get(), shells);
        assert_eq!(icons["future"].get(), "1.2300e+05");
        assert_eq!(icons["enabled"].get(), "false");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.tab_width_mode, "standard");
        assert_eq!(reloaded.tab_standard_width, 180);
        assert!(!reloaded.tab_icons.enabled);
        assert!(reloaded.tab_icons.agents);
        assert_eq!(reloaded.font_size, 23);
        assert_eq!(reloaded.tab_icons.shells.len(), 2);
        assert_eq!(
            reloaded.tab_icons.shells["pwsh"].icon.as_deref(),
            Some("python")
        );
        assert_eq!(
            reloaded.tab_icons.shells["pwsh"].color.as_deref(),
            Some("#123456")
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_width_mode_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = save_at(
            &path,
            &TabAppearanceEdit {
                tab_width_mode: Some("wide".to_string()),
                tab_standard_width: Some(200),
                tab_icons_enabled: Some(false),
            },
        )
        .expect_err("an unknown width mode is refused");

        assert!(error.contains("wide"), "{error}");
        assert!(error.contains("'adaptive' or 'standard'"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_width_mode_is_stored_with_the_case_and_spacing_of_its_choice() {
        let (path, _) = seeded(&AppConfig::default());

        save_at(
            &path,
            &TabAppearanceEdit {
                tab_width_mode: Some("  Standard ".to_string()),
                ..TabAppearanceEdit::default()
            },
        )
        .expect("mixed-case width mode");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.tab_width_mode, "standard");
        assert_eq!(
            reloaded.tab_standard_width,
            AppConfig::default().tab_standard_width
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_standard_width_outside_the_accepted_range_is_clamped() {
        let cases = [
            (0, 80),
            (20, 80),
            (79, 80),
            (80, 80),
            (300, 300),
            (301, 300),
        ];

        for (requested, expected) in cases {
            let mut config = AppConfig::default();
            TabAppearanceEdit {
                tab_standard_width: Some(requested),
                ..TabAppearanceEdit::default()
            }
            .apply_to_config(&mut config)
            .expect("width applies");
            assert_eq!(config.tab_standard_width, expected, "width {requested}");

            let (path, _) = seeded(&AppConfig::default());
            save_at(
                &path,
                &TabAppearanceEdit {
                    tab_standard_width: Some(requested),
                    ..TabAppearanceEdit::default()
                },
            )
            .expect("width save");
            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.tab_standard_width, expected, "width {requested}");
            fs::remove_file(path).expect("remove config");
        }

        assert_eq!(clamp_tab_standard_width(u16::MAX), 300);
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("damaged config");
            assert!(save_at(&path, &all_fields()).is_err());
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_config_whose_tab_icons_is_not_an_object_is_not_overwritten() {
        let (path, content) = seeded(&AppConfig::default());
        let damaged = content.replacen('{', r#"{"tab_icons":[],"#, 1);
        fs::write(&path, &damaged).expect("damaged tab icons");

        assert!(save_at(&path, &all_fields()).is_err());

        assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_edit_that_sets_no_field_leaves_the_config_alone() {
        let mut config = AppConfig {
            font_size: 19,
            ..AppConfig::default()
        };
        let before = serde_json::to_value(&config).expect("serialize config");

        TabAppearanceEdit::default()
            .apply_to_config(&mut config)
            .expect("empty edit");

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }

    #[test]
    fn a_refused_width_mode_applies_no_other_field() {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(
            TabAppearanceEdit {
                tab_width_mode: Some("fixed".to_string()),
                tab_standard_width: Some(200),
                tab_icons_enabled: Some(false),
            }
            .apply_to_config(&mut config)
            .is_err()
        );

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }
}
