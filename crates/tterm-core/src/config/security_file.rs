//! Persists the startup unlock prompt switch without replacing other settings
//! with a startup snapshot.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;

/// Updates whether the master password is asked for on startup in the shared
/// file format, or creates a complete first config.
pub fn save_prompt_unlock_vault_on_startup(enabled: bool) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), enabled)
}

pub(super) fn save_at(path: &Path, enabled: bool) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                prompt_unlock_vault_on_startup: enabled,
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
    let value = to_raw_value(&enabled).map_err(|error| error.to_string())?;
    fields.insert("prompt_unlock_vault_on_startup".into(), &value);
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_config() -> tempfile::TempDir {
        tempfile::tempdir().expect("a temporary directory")
    }

    #[test]
    fn keeps_unrelated_and_unknown_fields_when_saving_the_startup_prompt() {
        let directory = temp_config();
        let path = directory.path().join("config.json");
        save_at(&path, false).expect("create the config");
        let mut from_native = crate::config::load_config_at(&path).expect("load the config");
        from_native.font_size = 24;
        crate::config::compatible_file::save_at(&path, &from_native).expect("save the config");
        let extended = fs::read_to_string(&path)
            .expect("read the config")
            .replacen('{', r#"{"future":1.2300e+45,"#, 1);
        fs::write(&path, extended).expect("extend the config");

        save_at(&path, true).expect("save the startup prompt");

        let reloaded = crate::config::load_config_at(&path).expect("reload the config");
        assert_eq!(reloaded.font_size, 24);
        assert!(reloaded.prompt_unlock_vault_on_startup);
        assert!(
            fs::read_to_string(&path)
                .expect("read the config")
                .contains("1.2300e+45")
        );
    }

    #[test]
    fn a_missing_config_gets_every_default_and_the_new_switch() {
        let directory = temp_config();
        let path = directory.path().join("config.json");
        save_at(&path, true).expect("create the config");

        let reloaded = crate::config::load_config_at(&path).expect("reload the config");
        assert!(reloaded.prompt_unlock_vault_on_startup);
        assert_eq!(reloaded.theme, AppConfig::default().theme);
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let directory = temp_config();
        let path = directory.path().join("config.json");
        for damaged in ["{", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("write the damaged config");
            assert!(save_at(&path, true).is_err());
            assert_eq!(fs::read_to_string(&path).expect("read the config"), damaged);
        }
    }
}
