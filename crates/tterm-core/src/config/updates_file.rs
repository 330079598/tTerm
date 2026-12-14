//! Persists one Updates settings edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. A damaged file is never overwritten with defaults, and a channel
//! or check frequency the page cannot show is refused before anything is
//! written.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;

/// The release channels the page may store.
const UPDATE_CHANNELS: [&str; 2] = ["stable", "beta-dev"];

/// The automatic check intervals the page may store.
const UPDATE_CHECK_FREQUENCIES: [&str; 4] = ["daily", "every-3-days", "weekly", "never"];

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields the Updates settings page edits, with `None` for a field the
/// edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateSettingsEdit {
    /// Which release channel is followed: `"stable"` or `"beta-dev"`, refused
    /// when it is not one of them.
    pub update_channel: Option<String>,
    /// Whether a found update is downloaded without asking.
    pub auto_download_updates: Option<bool>,
    /// How often the client checks on its own: a value from
    /// [`UPDATE_CHECK_FREQUENCIES`], refused when it is not one of them.
    pub update_check_frequency: Option<String>,
}

/// The edit with every choice normalized, so the file and the in-memory config
/// cannot disagree about what a refused value means.
struct ResolvedEdit {
    update_channel: Option<&'static str>,
    auto_download_updates: Option<bool>,
    update_check_frequency: Option<&'static str>,
}

impl UpdateSettingsEdit {
    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// Every choice is checked before any field is applied, so a refused value
    /// cannot leave a half-applied edit.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        self.resolve()?.apply_to_config(config);
        Ok(())
    }

    /// Checks every choice the edit makes, keeping the normalized values.
    fn resolve(&self) -> Result<ResolvedEdit, String> {
        Ok(ResolvedEdit {
            update_channel: self
                .update_channel
                .as_deref()
                .map(parse_channel)
                .transpose()?,
            auto_download_updates: self.auto_download_updates,
            update_check_frequency: self
                .update_check_frequency
                .as_deref()
                .map(parse_check_frequency)
                .transpose()?,
        })
    }
}

impl ResolvedEdit {
    /// Writes every normalized choice into the in-memory config.
    fn apply_to_config(&self, config: &mut AppConfig) {
        if let Some(channel) = self.update_channel {
            config.update_channel = channel.to_owned();
        }
        if let Some(auto_download) = self.auto_download_updates {
            config.auto_download_updates = auto_download;
        }
        if let Some(frequency) = self.update_check_frequency {
            config.update_check_frequency = frequency.to_owned();
        }
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        if let Some(channel) = self.update_channel {
            insert(fields, "update_channel", channel)?;
        }
        if let Some(auto_download) = self.auto_download_updates {
            insert(fields, "auto_download_updates", &auto_download)?;
        }
        if let Some(frequency) = self.update_check_frequency {
            insert(fields, "update_check_frequency", frequency)?;
        }
        Ok(())
    }
}

/// Updates the Updates settings in the shared file format, or creates a
/// complete first config, and returns the saved settings.
pub fn save_update_settings(edit: &UpdateSettingsEdit) -> Result<AppConfig, String> {
    update_update_settings(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Updates settings at `path` without touching any field the edit
/// leaves unset.
pub fn update_update_settings(path: &Path, edit: &UpdateSettingsEdit) -> Result<AppConfig, String> {
    let _edit = super::edit::lock()?;
    // A refused value must change neither the file nor the returned config, so
    // every choice is checked before the file is read.
    let resolved = edit.resolve()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            resolved.apply_to_config(&mut config);
            super::compatible_file::save_at(path, &config)?;
            return normalized_at(path);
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
    resolved.write_fields(&mut fields)?;
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)?;
    normalized_at(path)
}

/// The settings as both clients read them after a save.
fn normalized_at(path: &Path) -> Result<AppConfig, String> {
    let loaded = super::load_config_at(path)?;
    super::app_config_normalize::normalize_loaded_config(&loaded).map_err(|error| {
        format!(
            "Cannot normalize the settings at '{}': {error}",
            path.display()
        )
    })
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

/// The channel the page's choice means, or an error naming the channels when
/// it is not one of them.
fn parse_channel(value: &str) -> Result<&'static str, String> {
    UPDATE_CHANNELS
        .into_iter()
        .find(|channel| *channel == value)
        .ok_or_else(|| {
            format!(
                "The update channel '{value}' is not one of {}.",
                UPDATE_CHANNELS.join(", ")
            )
        })
}

/// The check frequency the page's choice means, or an error naming the
/// frequencies when it is not one of them.
fn parse_check_frequency(value: &str) -> Result<&'static str, String> {
    UPDATE_CHECK_FREQUENCIES
        .into_iter()
        .find(|frequency| *frequency == value)
        .ok_or_else(|| {
            format!(
                "The update check frequency '{value}' is not one of {}.",
                UPDATE_CHECK_FREQUENCIES.join(", ")
            )
        })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
    }

    fn seeded(config: &AppConfig) -> (PathBuf, String) {
        let path = temp_path();
        let content = serde_json::to_string_pretty(config).expect("config serializes");
        fs::write(&path, &content).expect("seed config");
        (path, content)
    }

    fn every_field() -> UpdateSettingsEdit {
        UpdateSettingsEdit {
            update_channel: Some("beta-dev".to_string()),
            auto_download_updates: Some(false),
            update_check_frequency: Some("weekly".to_string()),
        }
    }

    #[test]
    fn saving_every_update_field_keeps_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 23,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = update_update_settings(&path, &every_field()).expect("update save");

        let on_disk = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&on_disk).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.font_size, 23);
        assert_eq!(reloaded.update_channel, "beta-dev");
        assert!(!reloaded.auto_download_updates);
        assert_eq!(reloaded.update_check_frequency, "weekly");
        assert_eq!(saved.update_channel, "beta-dev");
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        let saved = update_update_settings(&path, &every_field()).expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        assert_eq!(reloaded.update_channel, "beta-dev");
        assert!(!reloaded.auto_download_updates);
        assert_eq!(reloaded.update_check_frequency, "weekly");
        assert_eq!(saved.update_check_frequency, "weekly");
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn every_offered_channel_and_frequency_is_stored_and_any_other_is_refused() {
        for channel in UPDATE_CHANNELS {
            let (path, _) = seeded(&AppConfig::default());
            update_update_settings(
                &path,
                &UpdateSettingsEdit {
                    update_channel: Some(channel.to_string()),
                    ..UpdateSettingsEdit::default()
                },
            )
            .expect("offered channel saves");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.update_channel, channel);
            fs::remove_file(path).expect("remove config");
        }

        for frequency in UPDATE_CHECK_FREQUENCIES {
            let (path, _) = seeded(&AppConfig::default());
            update_update_settings(
                &path,
                &UpdateSettingsEdit {
                    update_check_frequency: Some(frequency.to_string()),
                    ..UpdateSettingsEdit::default()
                },
            )
            .expect("offered frequency saves");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.update_check_frequency, frequency);
            fs::remove_file(path).expect("remove config");
        }
    }

    #[test]
    fn an_unknown_channel_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = update_update_settings(
            &path,
            &UpdateSettingsEdit {
                update_channel: Some("nightly".to_string()),
                auto_download_updates: Some(true),
                ..UpdateSettingsEdit::default()
            },
        )
        .expect_err("an unknown channel is refused");

        assert!(error.contains("nightly"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_frequency_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = update_update_settings(
            &path,
            &UpdateSettingsEdit {
                update_check_frequency: Some("hourly".to_string()),
                ..UpdateSettingsEdit::default()
            },
        )
        .expect_err("an unknown frequency is refused");

        assert!(error.contains("hourly"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_file_is_not_created_when_a_choice_is_refused() {
        let path = temp_path();

        assert!(
            update_update_settings(
                &path,
                &UpdateSettingsEdit {
                    update_channel: Some("nightly".to_string()),
                    ..UpdateSettingsEdit::default()
                },
            )
            .is_err()
        );

        assert!(!path.exists());
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("damaged config");
            let edit = UpdateSettingsEdit {
                auto_download_updates: Some(true),
                ..UpdateSettingsEdit::default()
            };
            assert!(update_update_settings(&path, &edit).is_err());
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_edit_that_sets_no_field_leaves_the_config_alone() {
        let mut config = AppConfig {
            font_size: 19,
            ..AppConfig::default()
        };
        let before = serde_json::to_value(&config).expect("serialize config");

        UpdateSettingsEdit::default()
            .apply_to_config(&mut config)
            .expect("empty edit");

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );

        let (path, content) = seeded(&AppConfig::default());
        update_update_settings(&path, &UpdateSettingsEdit::default()).expect("empty file edit");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        let seeded_config: AppConfig = serde_json::from_str(&content).expect("parse seeded config");
        assert_eq!(
            serde_json::to_value(&reloaded).expect("serialize config"),
            serde_json::to_value(&seeded_config).expect("serialize config")
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_refused_choice_applies_no_other_field() {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(
            UpdateSettingsEdit {
                auto_download_updates: Some(false),
                update_check_frequency: Some("hourly".to_string()),
                ..UpdateSettingsEdit::default()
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
