//! Persists a Keyboard Shortcuts edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and replaces only the `keymap` field, so a setting another client
//! changed just before it, and a key this version does not know, survive the
//! save. The bindings are normalized exactly as `normalize_keymap` normalizes
//! them on load, so an invalid chord or an empty chord list never reaches the
//! file. A damaged file is never overwritten with defaults.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};
use serde_json::{Map, Value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::keymap::KeymapConfig;
use super::paths::ensure_config_dir;
use crate::keymap::config::normalize_keymap;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// Saves the keymap overrides and returns the configuration the file now holds.
///
/// Invalid chords, actions this version does not know and empty chord lists are
/// dropped first, so the returned configuration and the saved file agree.
pub fn save_keymap_settings(keymap: &KeymapConfig) -> Result<KeymapConfig, String> {
    save_at(&ensure_config_dir()?.join("config.json"), keymap)
}

/// Returns `keymap` in the form a save writes: chords in their canonical
/// serialization, unknown actions dropped, and an action whose chords all fail
/// to parse left to its default. An explicit `None` stays an unbind.
pub fn normalize_persisted_keymap(keymap: &KeymapConfig) -> KeymapConfig {
    KeymapConfig {
        bindings: normalize_keymap(Some(&as_json(keymap))).bindings,
    }
}

/// The keymap as the file format spells it, so the shared normalizer reads the
/// same values a config load would.
fn as_json(keymap: &KeymapConfig) -> Value {
    let bindings = keymap
        .bindings
        .iter()
        .map(|(action, chords)| {
            let chords = match chords {
                None => Value::Null,
                Some(chords) => Value::Array(chords.iter().cloned().map(Value::String).collect()),
            };
            (action.clone(), chords)
        })
        .collect();
    let mut object = Map::new();
    object.insert("bindings".to_owned(), Value::Object(bindings));
    Value::Object(object)
}

/// Replaces the `keymap` field in an already parsed config file, leaving every
/// other field as the file has it, or creates a complete first config.
pub(super) fn save_at(path: &Path, keymap: &KeymapConfig) -> Result<KeymapConfig, String> {
    let normalized = normalize_persisted_keymap(keymap);
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                keymap: normalized.clone(),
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
    fields.insert("keymap".to_owned(), value);
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)?;
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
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

    fn keymap(
        bindings: impl IntoIterator<Item = (&'static str, Option<Vec<&'static str>>)>,
    ) -> KeymapConfig {
        KeymapConfig {
            bindings: bindings
                .into_iter()
                .map(|(action, chords)| {
                    (
                        action.to_owned(),
                        chords.map(|chords| chords.into_iter().map(str::to_owned).collect()),
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        }
    }

    #[test]
    fn saving_the_keymap_keeps_unrelated_and_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 24,
            scrollback_lines: 4321,
            ..AppConfig::default()
        });
        let raw = r#"{"nested":[123456789012345678901234567890,1.2300e+45]}"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = save_at(
            &path,
            &keymap([
                ("terminal.find", Some(vec!["mod+j"])),
                ("editor.save", None),
            ]),
        )
        .expect("keymap save");

        let content = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&content).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.font_size, 24);
        assert_eq!(reloaded.scrollback_lines, 4321);
        assert_eq!(
            reloaded.keymap.bindings["terminal.find"],
            Some(vec!["mod+j".to_owned()])
        );
        assert_eq!(reloaded.keymap.bindings["editor.save"], None);
        assert_eq!(reloaded.keymap.bindings, saved.bindings);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn normalization_drops_unknown_actions_and_invalid_or_empty_chords() {
        let normalized = normalize_persisted_keymap(&keymap([
            ("terminal.find", Some(vec!["SHIFT+mod+J"])),
            ("terminal.clear", Some(vec!["not a chord"])),
            ("tabs.next", Some(vec![])),
            ("editor.save", None),
            ("future.action", Some(vec!["mod+x"])),
        ]));

        assert_eq!(
            normalized.bindings["terminal.find"],
            Some(vec!["mod+shift+j".to_owned()])
        );
        assert!(!normalized.bindings.contains_key("terminal.clear"));
        assert!(!normalized.bindings.contains_key("tabs.next"));
        assert_eq!(normalized.bindings["editor.save"], None);
        assert!(!normalized.bindings.contains_key("future.action"));
    }

    #[test]
    fn saving_an_empty_keymap_resets_every_override() {
        let (path, _) = seeded(&AppConfig::default());
        save_at(&path, &keymap([("terminal.find", Some(vec!["mod+j"]))]))
            .expect("first keymap save");

        let saved = save_at(&path, &KeymapConfig::default()).expect("reset keymap");

        assert!(saved.bindings.is_empty());
        let content = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&content).expect("parse config fields");
        assert_eq!(fields["keymap"].get(), r#"{"bindings":{}}"#);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert!(reloaded.keymap.bindings.is_empty());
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
            r#"{"theme":"default","keymap":{"bindings":{"terminal.find":5}}}"#,
        ] {
            fs::write(&path, damaged).expect("damaged config");
            assert!(
                save_at(&path, &KeymapConfig::default()).is_err(),
                "damaged config '{damaged}' was overwritten"
            );
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        let saved =
            save_at(&path, &keymap([("terminal.find", Some(vec!["mod+j"]))])).expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(
            reloaded.keymap.bindings["terminal.find"],
            Some(vec!["mod+j".to_owned()])
        );
        assert_eq!(reloaded.keymap.bindings, saved.bindings);
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        assert_eq!(reloaded.font_size, AppConfig::default().font_size);
        fs::remove_file(path).expect("remove config");
    }
}
