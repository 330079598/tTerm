//! Persists the custom agent map without replacing other settings with a
//! snapshot loaded earlier, matching the other single-page config writers.

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::paths::ensure_config_dir;
use crate::agents::custom::CustomAgent;
use crate::agents::custom::validate_custom_agents_map;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// Replaces the custom agents in the shared config file and returns the
/// normalized settings.
pub fn save_custom_agents(agents: BTreeMap<String, CustomAgent>) -> Result<AppConfig, String> {
    save_custom_agents_in(&ensure_config_dir()?.join("config.json"), agents)
}

/// Replaces the custom agents at `path`, leaving every other field as it was.
pub fn save_custom_agents_in(
    path: &Path,
    agents: BTreeMap<String, CustomAgent>,
) -> Result<AppConfig, String> {
    let _edit = super::edit::lock()?;
    // A refused agent must change neither the file nor the returned config,
    // so every entry is validated before the file is read.
    let validated = validate_custom_agents_map(&agents)?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let config = AppConfig {
                custom_agents: validated,
                ..AppConfig::default()
            };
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
    insert(&mut fields, "custom_agents", &validated)?;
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

#[cfg(test)]
mod tests;
