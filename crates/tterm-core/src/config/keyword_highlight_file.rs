//! Persists a Highlighting edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and replaces only the `keyword_highlight` field, so a setting
//! another client changed just before it, and a key this version does not know,
//! survive the save. The rules are normalized by the editing helpers, which the
//! page also uses for its previews. A damaged file is never overwritten with
//! defaults.
//!
//! The file keeps [`super::keyword_highlight::KeywordHighlightConfig`] while
//! the editing helpers use [`crate::keyword_highlight::KeywordHighlightConfig`].
//! Both describe the same JSON object, so the conversions below only move the
//! values between the two types and never normalize on their own.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::keyword_highlight::{
    HighlightRule as ConfigRule, HighlightSet as ConfigSet,
    KeywordHighlightConfig as ConfigHighlightConfig,
};
use super::paths::ensure_config_dir;
use crate::keyword_highlight::{KeywordHighlightConfig, normalize_keyword_highlight_config};
use tterm_terminal::keyword_highlight::{HighlightRule, HighlightSet};

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// Converts the persisted configuration into the editing helpers' type.
pub fn to_runtime_highlight_config(config: &ConfigHighlightConfig) -> KeywordHighlightConfig {
    KeywordHighlightConfig {
        enabled: config.enabled,
        default_set: config.default_set.clone(),
        alternate_screen: config.alternate_screen,
        sets: config
            .sets
            .as_ref()
            .map(|sets| sets.iter().map(to_runtime_set).collect()),
    }
}

/// Converts the editing helpers' configuration back into the persisted type.
pub fn from_runtime_highlight_config(config: &KeywordHighlightConfig) -> ConfigHighlightConfig {
    ConfigHighlightConfig {
        enabled: config.enabled,
        default_set: config.default_set.clone(),
        alternate_screen: config.alternate_screen,
        sets: config
            .sets
            .as_ref()
            .map(|sets| sets.iter().map(from_runtime_set).collect()),
    }
}

/// Returns `config` in the form a save writes, using the same normalization as
/// the page's previews.
pub fn normalize_persisted_highlight(config: &ConfigHighlightConfig) -> ConfigHighlightConfig {
    // The runtime configuration is a plain struct of strings, flags and lists,
    // so it always has a JSON form.
    let value = serde_json::to_value(to_runtime_highlight_config(config)).unwrap_or_default();
    from_runtime_highlight_config(&normalize_keyword_highlight_config(&value))
}

/// Saves the highlight sets and returns the configuration the file now holds.
///
/// Rules and sets this version cannot use are dropped first, so the returned
/// configuration and the saved file agree.
pub fn save_keyword_highlight_settings(
    config: &ConfigHighlightConfig,
) -> Result<ConfigHighlightConfig, String> {
    save_at(&ensure_config_dir()?.join("config.json"), config)
}

fn to_runtime_set(set: &ConfigSet) -> HighlightSet {
    HighlightSet {
        id: set.id.clone(),
        name: set.name.clone(),
        rules: set.rules.iter().map(to_runtime_rule).collect(),
    }
}

fn to_runtime_rule(rule: &ConfigRule) -> HighlightRule {
    HighlightRule {
        id: rule.id.clone(),
        enabled: rule.enabled,
        pattern: rule.pattern.clone(),
        kind: rule.kind.clone(),
        case_sensitive: rule.case_sensitive,
        whole_word: rule.whole_word,
        foreground: rule.foreground.clone(),
        background: rule.background.clone(),
    }
}

fn from_runtime_set(set: &HighlightSet) -> ConfigSet {
    ConfigSet {
        id: set.id.clone(),
        name: set.name.clone(),
        rules: set.rules.iter().map(from_runtime_rule).collect(),
    }
}

fn from_runtime_rule(rule: &HighlightRule) -> ConfigRule {
    ConfigRule {
        id: rule.id.clone(),
        enabled: rule.enabled,
        pattern: rule.pattern.clone(),
        kind: rule.kind.clone(),
        case_sensitive: rule.case_sensitive,
        whole_word: rule.whole_word,
        foreground: rule.foreground.clone(),
        background: rule.background.clone(),
    }
}

/// Replaces the `keyword_highlight` field in an already parsed config file,
/// leaving every other field as the file has it, or creates a complete first
/// config.
pub(super) fn save_at(
    path: &Path,
    config: &ConfigHighlightConfig,
) -> Result<ConfigHighlightConfig, String> {
    let normalized = normalize_persisted_highlight(config);
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                keyword_highlight: normalized.clone(),
                ..AppConfig::default()
            };
            super::compatible_file::save_at(path, &config)?;
            return Ok(normalized);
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
    let value = to_raw_value(&normalized).map_err(|error| error.to_string())?;
    fields.insert("keyword_highlight".to_owned(), value);
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use std::fs;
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

    fn sample() -> ConfigHighlightConfig {
        ConfigHighlightConfig {
            enabled: false,
            default_set: "net".to_owned(),
            alternate_screen: true,
            sets: Some(vec![ConfigSet {
                id: "net".to_owned(),
                name: "Network".to_owned(),
                rules: vec![
                    ConfigRule {
                        id: "r1".to_owned(),
                        pattern: "denied".to_owned(),
                        foreground: Some("#FF0000".to_owned()),
                        background: Some("yellow".to_owned()),
                        ..ConfigRule::default()
                    },
                    ConfigRule {
                        id: "r2".to_owned(),
                        enabled: false,
                        pattern: "\\bdown\\b".to_owned(),
                        kind: "regex".to_owned(),
                        case_sensitive: true,
                        whole_word: true,
                        ..ConfigRule::default()
                    },
                ],
            }]),
        }
    }

    #[test]
    fn the_conversions_round_trip_without_losing_anything() {
        let config = sample();
        assert_eq!(
            from_runtime_highlight_config(&to_runtime_highlight_config(&config)),
            config
        );
        let runtime = KeywordHighlightConfig {
            sets: Some(vec![HighlightSet {
                id: String::new(),
                name: String::new(),
                rules: vec![HighlightRule {
                    id: String::new(),
                    pattern: " ".to_owned(),
                    kind: "future-kind".to_owned(),
                    foreground: Some("chartreuse".to_owned()),
                    ..HighlightRule::default()
                }],
            }]),
            ..KeywordHighlightConfig::default()
        };
        assert_eq!(
            to_runtime_highlight_config(&from_runtime_highlight_config(&runtime)),
            runtime
        );
    }

    #[test]
    fn normalization_keeps_usable_rules_and_drops_the_rest() {
        let config = ConfigHighlightConfig {
            enabled: true,
            default_set: String::new(),
            alternate_screen: false,
            sets: Some(vec![
                ConfigSet {
                    id: String::new(),
                    ..ConfigSet::default()
                },
                ConfigSet {
                    id: "net".to_owned(),
                    rules: vec![
                        ConfigRule {
                            id: "r1".to_owned(),
                            pattern: "denied".to_owned(),
                            foreground: Some("#FF0000".to_owned()),
                            background: Some("chartreuse".to_owned()),
                            ..ConfigRule::default()
                        },
                        ConfigRule {
                            id: String::new(),
                            pattern: "ignored".to_owned(),
                            ..ConfigRule::default()
                        },
                    ],
                    ..ConfigSet::default()
                },
            ]),
        };

        let normalized = normalize_persisted_highlight(&config);

        assert_eq!(normalized.default_set, "builtin");
        let sets = normalized.sets.expect("the usable set survives");
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].id, "net");
        assert_eq!(sets[0].rules.len(), 1);
        assert_eq!(sets[0].rules[0].foreground.as_deref(), Some("#ff0000"));
        assert_eq!(sets[0].rules[0].background, None);
    }

    #[test]
    fn a_configuration_without_sets_stays_without_sets() {
        let (path, _) = seeded(&AppConfig::default());

        let saved = save_at(&path, &ConfigHighlightConfig::default()).expect("highlight save");

        assert!(saved.sets.is_none());
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.keyword_highlight, ConfigHighlightConfig::default());
        assert!(reloaded.keyword_highlight.sets.is_none());
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn saving_the_sets_keeps_unrelated_and_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 24,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+45,null]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = save_at(&path, &sample()).expect("highlight save");

        let content = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&content).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let runtime = to_runtime_highlight_config(&saved);
        let stored = serde_json::to_string(&runtime).expect("runtime config serializes");
        assert_eq!(fields["keyword_highlight"].get(), stored);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.font_size, 24);
        assert_eq!(reloaded.keyword_highlight, saved);
        assert_eq!(reloaded.keyword_highlight.default_set, "net");
        assert!(!reloaded.keyword_highlight.enabled);
        assert!(reloaded.keyword_highlight.alternate_screen);
        assert_eq!(
            reloaded.keyword_highlight.sets.expect("sets survive")[0].rules[0]
                .foreground
                .as_deref(),
            Some("#ff0000")
        );
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in [
            "{",
            "[]",
            "null",
            r#"{"theme":false}"#,
            r#"{"theme":"default","keyword_highlight":false}"#,
        ] {
            fs::write(&path, damaged).expect("damaged config");
            assert!(
                save_at(&path, &ConfigHighlightConfig::default()).is_err(),
                "damaged config '{damaged}' was overwritten"
            );
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        let saved = save_at(&path, &sample()).expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.keyword_highlight, saved);
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        assert_eq!(reloaded.font_size, AppConfig::default().font_size);
        assert_eq!(
            reloaded.keyword_highlight.sets.expect("sets exist").len(),
            1
        );
        fs::remove_file(path).expect("remove config");
    }
}
