//! Persists the jump-host notice switch without replacing other settings
//! with a startup snapshot.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;

/// Saves whether a ready SSH session through jump hosts shows its route.
pub fn save_show_jump_host_connection_info(show: bool) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), show)
}

pub(super) fn save_at(path: &Path, show: bool) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                show_jump_host_connection_info: show,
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
    let value = to_raw_value(&show).map_err(|error| error.to_string())?;
    fields.insert("show_jump_host_connection_info".into(), &value);
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary_config(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("{name}-{}.json", uuid::Uuid::new_v4()))
    }

    #[test]
    fn keeps_unrelated_and_unknown_fields_when_saving_the_notice_switch() {
        let path = temporary_config("config");
        save_at(&path, true).unwrap();
        let mut from_native = crate::config::load_config_at(&path).unwrap();
        from_native.font_size = 24;
        crate::config::compatible_file::save_at(&path, &from_native).unwrap();
        let extended =
            fs::read_to_string(&path)
                .unwrap()
                .replacen('{', r#"{"future":1.2300e+45,"#, 1);
        fs::write(&path, extended).unwrap();

        save_at(&path, false).unwrap();

        let reloaded = crate::config::load_config_at(&path).unwrap();
        assert_eq!(
            (reloaded.font_size, reloaded.show_jump_host_connection_info),
            (24, false)
        );
        assert!(fs::read_to_string(&path).unwrap().contains("1.2300e+45"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_missing_file_starts_from_a_complete_default_config() {
        let path = temporary_config("config");

        save_at(&path, false).unwrap();

        let reloaded = crate::config::load_config_at(&path).unwrap();
        assert!(!reloaded.show_jump_host_connection_info);
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temporary_config("config");
        for damaged in ["{", r#"{"theme":false}"#] {
            fs::write(&path, damaged).unwrap();
            assert!(save_at(&path, false).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), damaged);
        }
        fs::remove_file(path).unwrap();
    }
}
