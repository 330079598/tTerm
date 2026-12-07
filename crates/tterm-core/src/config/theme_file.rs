//! Persists a theme choice without replacing other settings with a startup
//! snapshot.
//!
//! The native client repaints from the accepted save and also loads these
//! fields on the next launch. The edit writes the fields that differ from the
//! caller's snapshot, in one atomic replacement, so an unrelated setting, a key
//! this version does not know, or a custom theme id another client saved
//! survives. A changed field must name one of the six built-in themes, a
//! theme in the bundled library, or a saved custom theme.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;
use crate::theme::catalog::load_theme_catalog;
use crate::theme::definitions;

/// The theme fields the settings pages share with `config.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeSettings {
    /// The theme shown when the client does not follow the system.
    pub theme: String,
    /// Whether the light and dark slots follow the system appearance.
    pub follow_system: bool,
    /// The theme for a light system appearance.
    pub theme_light: String,
    /// The theme for a dark system appearance.
    pub theme_dark: String,
}

impl From<&AppConfig> for ThemeSettings {
    fn from(config: &AppConfig) -> Self {
        Self {
            theme: config.theme.clone(),
            follow_system: config.theme_follow_system,
            theme_light: config.theme_light.clone(),
            theme_dark: config.theme_dark.clone(),
        }
    }
}

/// Replaces the changed theme fields in the shared config file.
///
/// `previous` is the snapshot the caller last loaded or saved. Only a field
/// that differs from it is written. A changed id that is not one of the six
/// built-in themes or a theme in the bundled library, or an unreadable config,
/// leaves the file as it was. The result carries every theme value the next
/// launch will load.
pub fn save_theme_settings(
    previous: &AppConfig,
    settings: ThemeSettings,
) -> Result<ThemeSettings, String> {
    save_theme_settings_with_custom_ids(previous, settings, &[])
}

/// Replaces the changed theme fields, accepting the saved custom theme ids.
///
/// The native client loads the custom themes from the database before it saves
/// a choice that names one of them. A custom id follows the same rules as
/// [`save_theme_settings`]; the ids also let an older id that no longer
/// carries the `custom-` prefix be staged.
pub fn save_theme_settings_with_custom_ids(
    previous: &AppConfig,
    settings: ThemeSettings,
    custom_ids: &[String],
) -> Result<ThemeSettings, String> {
    save_at_with_custom_ids(
        &ensure_config_dir()?.join("config.json"),
        previous,
        settings,
        custom_ids,
    )
}

#[cfg(test)]
pub(super) fn save_at(
    path: &Path,
    previous: &AppConfig,
    settings: ThemeSettings,
) -> Result<ThemeSettings, String> {
    save_at_with_custom_ids(path, previous, settings, &[])
}

fn save_at_with_custom_ids(
    path: &Path,
    previous: &AppConfig,
    settings: ThemeSettings,
    custom_ids: &[String],
) -> Result<ThemeSettings, String> {
    let previous = ThemeSettings::from(previous);
    let _edit = super::edit::lock()?;
    let mut config = super::load_config_at(path)?;
    if settings != previous {
        apply_theme_settings_with_custom_ids(&mut config, &previous, &settings, custom_ids)?;
        super::compatible_file::save_at(path, &config)?;
        config = super::load_config_at(path)?;
    }
    Ok(ThemeSettings::from(&config))
}

/// Applies only the changed theme fields to `config`.
///
/// Every changed id is checked before anything is written, so an invalid
/// draft cannot leave a half-applied edit. The returned snapshot describes
/// the config after the edit. Test writers use the same rules as the file
/// path.
pub fn apply_theme_settings(
    config: &mut AppConfig,
    previous: &ThemeSettings,
    settings: &ThemeSettings,
) -> Result<ThemeSettings, String> {
    apply_theme_settings_with_custom_ids(config, previous, settings, &[])
}

/// Applies only the changed theme fields, accepting the saved custom ids.
///
/// A changed id may name a built-in theme, a bundled library theme, a saved
/// custom theme, or carry the `custom-` prefix the frontend assigns.
pub fn apply_theme_settings_with_custom_ids(
    config: &mut AppConfig,
    previous: &ThemeSettings,
    settings: &ThemeSettings,
    custom_ids: &[String],
) -> Result<ThemeSettings, String> {
    let theme = changed_id("theme", &previous.theme, &settings.theme, custom_ids)?;
    let theme_light = changed_id(
        "light appearance",
        &previous.theme_light,
        &settings.theme_light,
        custom_ids,
    )?;
    let theme_dark = changed_id(
        "dark appearance",
        &previous.theme_dark,
        &settings.theme_dark,
        custom_ids,
    )?;
    if settings.follow_system != previous.follow_system {
        config.theme_follow_system = settings.follow_system;
    }
    if let Some(id) = theme {
        config.theme = id.to_string();
    }
    if let Some(id) = theme_light {
        config.theme_light = id.to_string();
    }
    if let Some(id) = theme_dark {
        config.theme_dark = id.to_string();
    }
    Ok(ThemeSettings::from(&*config))
}

/// Returns the new id when the field changed, refusing a value neither the
/// built-in themes, the bundled library nor a saved custom theme can render.
fn changed_id<'a>(
    field: &str,
    previous: &str,
    next: &'a str,
    custom_ids: &[String],
) -> Result<Option<&'a str>, String> {
    if previous == next {
        return Ok(None);
    }
    if known_theme_id(next, custom_ids) {
        return Ok(Some(next));
    }
    Err(format!(
        "The {field} theme '{next}' is not one of the six built-in themes: Default, Light, Ocean, Forest, Sunset or Ubuntu, nor a theme in the bundled library, nor a saved custom theme."
    ))
}

/// Whether an id names a custom theme the editor saved.
///
/// The frontend builds these as `custom-{milliseconds}-{random suffix}`. Any
/// non-empty prefix match is accepted, so a theme the database still holds
/// keeps working; an id with whitespace is never one of them.
pub fn is_custom_theme_id(theme_id: &str) -> bool {
    let Some(rest) = theme_id.strip_prefix("custom-") else {
        return false;
    };
    !rest.is_empty() && !theme_id.chars().any(char::is_whitespace)
}

/// Whether the native client can render an id as a preset, library or custom
/// theme.
fn known_theme_id(theme_id: &str, custom_ids: &[String]) -> bool {
    definitions::get_preset_theme(theme_id).is_some()
        || load_theme_catalog().is_ok_and(|themes| themes.iter().any(|theme| theme.id == theme_id))
        || custom_ids.iter().any(|id| id == theme_id)
        || is_custom_theme_id(theme_id)
}

/// Replaces the starred themes in the shared config file.
///
/// Every other field, including a key this version does not know, is kept as
/// the file has it. Empty and whitespace-only ids are dropped and a repeated
/// id keeps its first position, matching the normalization the strict config
/// load applies.
pub fn save_favorite_themes(favorites: &[String]) -> Result<Vec<String>, String> {
    save_favorite_themes_at(&ensure_config_dir()?.join("config.json"), favorites)
}

pub(super) fn save_favorite_themes_at(
    path: &Path,
    favorites: &[String],
) -> Result<Vec<String>, String> {
    let favorites = normalize_favorites(favorites);
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            config.favorite_themes.clone_from(&favorites);
            super::compatible_file::save_at(path, &config)?;
            return Ok(favorites);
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
    let mut fields: IndexMap<String, Box<RawValue>> = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    let raw = to_raw_value(&favorites).map_err(|error| error.to_string())?;
    fields.insert("favorite_themes".to_string(), raw);
    let bytes = serde_json::to_vec_pretty(&fields)
        .map_err(|error| format!("Cannot write settings fields: {error}"))?;
    atomic_write(path, bytes)?;
    Ok(favorites)
}

fn normalize_favorites(favorites: &[String]) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::with_capacity(favorites.len());
    for id in favorites {
        if id.trim().is_empty() || normalized.contains(id) {
            continue;
        }
        normalized.push(id.clone());
    }
    normalized
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn seeded(config: &AppConfig) -> (PathBuf, String) {
        let path = std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()));
        let content = serde_json::to_string_pretty(config).expect("config serializes");
        fs::write(&path, &content).expect("seed config");
        (path, content)
    }

    #[test]
    fn a_theme_edit_keeps_unrelated_and_unknown_settings() {
        let config = AppConfig {
            scrollback_lines: 12_345,
            font_family: "Fixture Mono".to_string(),
            theme: "default".to_string(),
            ..AppConfig::default()
        };
        let (path, content) = seeded(&config);
        let extended = content.replacen(
            '{',
            r#"{"future_setting":{"precision":123456789012345678901234567890},"#,
            1,
        );
        fs::write(&path, &extended).expect("extend config");

        let saved = save_at(
            &path,
            &config,
            ThemeSettings {
                theme: "ocean".to_string(),
                follow_system: true,
                theme_light: "light".to_string(),
                theme_dark: "forest".to_string(),
            },
        )
        .expect("theme save");

        assert_eq!(saved.theme, "ocean");
        assert!(saved.follow_system);
        assert_eq!(saved.theme_light, "light");
        assert_eq!(saved.theme_dark, "forest");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, "ocean");
        assert!(reloaded.theme_follow_system);
        assert_eq!(reloaded.theme_light, "light");
        assert_eq!(reloaded.theme_dark, "forest");
        assert_eq!(reloaded.scrollback_lines, 12_345);
        assert_eq!(reloaded.font_family, "Fixture Mono");
        let saved_json = fs::read_to_string(&path).expect("read config");
        let fields: indexmap::IndexMap<String, &serde_json::value::RawValue> =
            serde_json::from_str(&saved_json).expect("parse config fields");
        assert_eq!(
            fields["future_setting"].get(),
            r#"{"precision":123456789012345678901234567890}"#
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unchanged_field_keeps_a_theme_id_the_native_client_cannot_show() {
        let config = AppConfig {
            theme: "custom-from-tauri".to_string(),
            theme_light: "catalog:fixture".to_string(),
            ..AppConfig::default()
        };
        let (path, _) = seeded(&config);

        let saved = save_at(
            &path,
            &config,
            ThemeSettings {
                theme: "custom-from-tauri".to_string(),
                follow_system: true,
                theme_light: "catalog:fixture".to_string(),
                theme_dark: "sunset".to_string(),
            },
        )
        .expect("theme save");

        assert_eq!(saved.theme, "custom-from-tauri");
        assert_eq!(saved.theme_light, "catalog:fixture");
        assert_eq!(saved.theme_dark, "sunset");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, "custom-from-tauri");
        assert_eq!(reloaded.theme_light, "catalog:fixture");
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_bundled_library_theme_can_be_staged_in_every_slot() {
        let themes = load_theme_catalog().expect("the bundled catalog");
        let light = themes
            .iter()
            .find(|theme| !theme.is_dark())
            .expect("a light library theme");
        let dark = themes
            .iter()
            .find(|theme| theme.is_dark())
            .expect("a dark library theme");
        let config = AppConfig {
            scrollback_lines: 54_321,
            ..AppConfig::default()
        };
        let (path, _) = seeded(&config);

        let saved = save_at(
            &path,
            &config,
            ThemeSettings {
                theme: light.id.clone(),
                follow_system: true,
                theme_light: light.id.clone(),
                theme_dark: dark.id.clone(),
            },
        )
        .expect("library theme save");

        assert_eq!(saved.theme, light.id);
        assert!(saved.follow_system);
        assert_eq!(saved.theme_light, light.id);
        assert_eq!(saved.theme_dark, dark.id);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, light.id);
        assert!(reloaded.theme_follow_system);
        assert_eq!(reloaded.theme_light, light.id);
        assert_eq!(reloaded.theme_dark, dark.id);
        assert_eq!(
            reloaded.scrollback_lines, 54_321,
            "a library theme edit keeps the rest of the config"
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_library_id_leaves_the_file_untouched() {
        let (path, content) = seeded(&AppConfig::default());
        let error = save_at(
            &path,
            &AppConfig::default(),
            ThemeSettings {
                theme: "catalog:No Such Bundled Theme".to_string(),
                follow_system: false,
                theme_light: "light".to_string(),
                theme_dark: "default".to_string(),
            },
        )
        .expect_err("an unknown library id is refused");

        assert!(error.contains("catalog:No Such Bundled Theme"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_changed_id_leaves_the_file_untouched() {
        let (path, content) = seeded(&AppConfig::default());
        let error = save_at(
            &path,
            &AppConfig::default(),
            ThemeSettings {
                theme: "missing-theme".to_string(),
                follow_system: false,
                theme_light: "light".to_string(),
                theme_dark: "default".to_string(),
            },
        )
        .expect_err("an unknown theme id is refused");

        assert!(error.contains("missing-theme"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_custom_theme_id_can_be_staged_in_every_slot() {
        let config = AppConfig::default();
        let (path, _) = seeded(&config);
        let custom_ids = vec!["legacy-custom-id".to_string()];
        let saved = save_at_with_custom_ids(
            &path,
            &config,
            ThemeSettings {
                theme: "custom-1700000000000-abc123xyz".to_string(),
                follow_system: true,
                theme_light: "legacy-custom-id".to_string(),
                theme_dark: "custom-1700000000001-def456uvw".to_string(),
            },
            &custom_ids,
        )
        .expect("custom theme ids are staged");

        assert_eq!(saved.theme, "custom-1700000000000-abc123xyz");
        assert_eq!(saved.theme_light, "legacy-custom-id");
        assert_eq!(saved.theme_dark, "custom-1700000000001-def456uvw");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, saved.theme);
        assert_eq!(reloaded.theme_light, saved.theme_light);
        assert_eq!(reloaded.theme_dark, saved.theme_dark);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn empty_or_whitespace_custom_ids_stay_refused() {
        for invalid in [
            "",
            "custom-",
            "custom- 1700000000000-abc",
            "custom-with space",
        ] {
            let (path, content) = seeded(&AppConfig::default());
            let error = save_at(
                &path,
                &AppConfig::default(),
                ThemeSettings {
                    theme: invalid.to_string(),
                    follow_system: false,
                    theme_light: "light".to_string(),
                    theme_dark: "default".to_string(),
                },
            )
            .expect_err("an invalid custom id is refused");
            assert!(error.contains(invalid), "{error}");
            assert_eq!(fs::read_to_string(&path).expect("read config"), content);
            fs::remove_file(path).expect("remove config");
        }
        assert!(is_custom_theme_id("custom-1700000000000-abc"));
        assert!(!is_custom_theme_id("custom-"));
        assert!(!is_custom_theme_id("custom"));
    }

    #[test]
    fn favorite_themes_round_trip_and_keep_unknown_keys() {
        let (path, content) = seeded(&AppConfig::default());
        let extended = content.replacen('{', r#"{"future_setting":{"keep":true},"#, 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = save_favorite_themes_at(
            &path,
            &[
                "catalog:nord".to_string(),
                "".to_string(),
                "custom-1700000000000-abc".to_string(),
                "catalog:nord".to_string(),
                "   ".to_string(),
                "ocean".to_string(),
            ],
        )
        .expect("favorites save");

        assert_eq!(saved, ["catalog:nord", "custom-1700000000000-abc", "ocean"]);
        let saved_json = fs::read_to_string(&path).expect("read config");
        let fields: indexmap::IndexMap<String, &serde_json::value::RawValue> =
            serde_json::from_str(&saved_json).expect("parse config fields");
        assert_eq!(fields["future_setting"].get(), r#"{"keep":true}"#);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(
            reloaded.favorite_themes,
            ["catalog:nord", "custom-1700000000000-abc", "ocean"]
        );
        fs::remove_file(path).expect("remove config");
    }
}
