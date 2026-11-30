//! Persists a live close-behavior edit without replacing other settings with a startup snapshot.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;
use crate::background::CloseBehavior;

/// Updates the close behavior in the shared file format, or creates a complete first config.
pub fn save_close_behavior(behavior: CloseBehavior) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), behavior)
}

pub(super) fn save_at(path: &Path, behavior: CloseBehavior) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                close_behavior: behavior.as_str().to_owned(),
                ..AppConfig::default()
            };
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
    let mut fields: IndexMap<String, &RawValue> = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    let value = to_raw_value(behavior.as_str()).map_err(|error| error.to_string())?;
    fields.insert("close_behavior".into(), &value);
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_unrelated_and_unknown_fields_when_saving_close_behavior() {
        let path = std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()));
        save_at(&path, CloseBehavior::Ask).unwrap();
        let mut from_native = crate::config::load_config_at(&path).unwrap();
        from_native.font_size = 24;
        crate::config::compatible_file::save_at(&path, &from_native).unwrap();
        let extended =
            fs::read_to_string(&path)
                .unwrap()
                .replacen('{', r#"{"future":1.2300e+45,"#, 1);
        fs::write(&path, extended).unwrap();
        save_at(&path, CloseBehavior::Tray).unwrap();
        let reloaded = crate::config::load_config_at(&path).unwrap();
        assert_eq!(
            (reloaded.font_size, reloaded.close_behavior.as_str()),
            (24, "tray")
        );
        assert!(fs::read_to_string(&path).unwrap().contains("1.2300e+45"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()));
        for damaged in ["{", r#"{"theme":false}"#] {
            fs::write(&path, damaged).unwrap();
            assert!(save_at(&path, CloseBehavior::Quit).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
        }
        fs::remove_file(path).unwrap();
    }
}
