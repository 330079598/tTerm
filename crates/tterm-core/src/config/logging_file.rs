//! Persists one Logging settings edit without replacing other settings with a
//! snapshot the page loaded earlier, and applies the saved choices to the
//! running log manager.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. A damaged file is never overwritten with defaults.
//!
//! Input recording writes what the user types, including passwords typed at
//! prompts that do not echo, so turning it on requires an explicit confirmation
//! in the edit. An edit that asks for it without one is refused before the file
//! is read. Every other choice is checked and normalized the same way, so a
//! refused edit changes neither the file nor the running manager.

use std::{fs, io::ErrorKind, ops::RangeInclusive, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::{TERMINAL_LOG_MAX_RETENTION_DAYS, TERMINAL_LOG_MAX_TOTAL_MB};
use super::paths::ensure_config_dir;
use crate::session_log::{LogContext, SessionLogState};

/// The formats the log manager can write.
const LOG_FORMATS: [&str; 3] = ["raw", "plain", "both"];
/// The smallest and largest log file size the manager accepts, in MiB.
const MAX_FILE_SIZE_MB_RANGE: RangeInclusive<u32> = 1..=1024;
/// The longest name template the settings page accepts.
const MAX_NAME_TEMPLATE_CHARS: usize = 180;
/// The folders below the log directory a name template may use; the same
/// bound the log manager enforces.
const MAX_FOLDER_DEPTH: usize = crate::session_log::library::MAX_FOLDER_DEPTH;
/// The folders below the log directory a name template may use, plus the file
/// name itself.
const MAX_NAME_TEMPLATE_PARTS: usize = MAX_FOLDER_DEPTH + 1;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The Logging settings page's fields, with `None` for a field the edit leaves
/// as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoggingSettingsEdit {
    /// Whether sessions are logged unless their connection or tab says
    /// otherwise.
    pub terminal_log_enabled: Option<bool>,
    /// Where log files are written, trimmed; empty means the default
    /// `logs` folder beside the config file.
    pub terminal_log_directory: Option<String>,
    /// Which files a session writes: `"raw"`, `"plain"` or `"both"`, refused
    /// when it is not one of them.
    pub terminal_log_format: Option<String>,
    /// The folders and file name for each session's log, trimmed; refused
    /// when it is empty, too long or too deep.
    pub terminal_log_name_template: Option<String>,
    /// The size at which a log starts a new file, in MiB, clamped to
    /// `1..=1024`.
    pub terminal_log_max_file_size_mb: Option<u32>,
    /// Whether finished log files are gzipped.
    pub terminal_log_compress: Option<bool>,
    /// Whether each line of a plain-text log starts with when it appeared.
    pub terminal_log_plain_timestamps: Option<bool>,
    /// Whether typed input is also logged. Turning this on writes passwords
    /// typed at prompts that do not echo, so it requires
    /// [`Self::record_input_confirmed`].
    pub terminal_log_record_input: Option<bool>,
    /// The user was shown that recording input can write passwords and other
    /// secrets to disk and agreed to it. Only read when
    /// [`Self::terminal_log_record_input`] is `Some(true)`; turning input
    /// recording off needs no confirmation.
    pub record_input_confirmed: bool,
    /// Remove logs last written more than this many days ago, clamped to
    /// `0..=TERMINAL_LOG_MAX_RETENTION_DAYS`; 0 keeps them.
    pub terminal_log_retention_days: Option<u32>,
    /// Remove the oldest logs while all of them take more than this many MiB,
    /// clamped to `0..=TERMINAL_LOG_MAX_TOTAL_MB`; 0 is no limit.
    pub terminal_log_max_total_mb: Option<u32>,
}

/// The edit with every choice checked and normalized, so the file, the
/// in-memory config and the running manager cannot disagree about what a
/// clamped or trimmed value means.
struct ResolvedEdit {
    enabled: Option<bool>,
    directory: Option<String>,
    format: Option<&'static str>,
    name_template: Option<String>,
    max_file_size_mb: Option<u32>,
    compress: Option<bool>,
    plain_timestamps: Option<bool>,
    record_input: Option<bool>,
    retention_days: Option<u32>,
    max_total_mb: Option<u32>,
}

impl LoggingSettingsEdit {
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
        if self.terminal_log_record_input == Some(true) && !self.record_input_confirmed {
            return Err(
                "Recording terminal input was not confirmed. Show the warning that \
                 passwords typed at prompts may be written to logs before turning it on."
                    .to_string(),
            );
        }
        Ok(ResolvedEdit {
            enabled: self.terminal_log_enabled,
            directory: self
                .terminal_log_directory
                .as_deref()
                .map(|directory| directory.trim().to_owned()),
            format: self
                .terminal_log_format
                .as_deref()
                .map(normalize_format)
                .transpose()?,
            name_template: self
                .terminal_log_name_template
                .as_deref()
                .map(normalize_name_template)
                .transpose()?,
            max_file_size_mb: self.terminal_log_max_file_size_mb.map(|size| {
                size.clamp(
                    *MAX_FILE_SIZE_MB_RANGE.start(),
                    *MAX_FILE_SIZE_MB_RANGE.end(),
                )
            }),
            compress: self.terminal_log_compress,
            plain_timestamps: self.terminal_log_plain_timestamps,
            record_input: self.terminal_log_record_input,
            retention_days: self
                .terminal_log_retention_days
                .map(|days| days.min(TERMINAL_LOG_MAX_RETENTION_DAYS)),
            max_total_mb: self
                .terminal_log_max_total_mb
                .map(|total| total.min(TERMINAL_LOG_MAX_TOTAL_MB)),
        })
    }
}

impl ResolvedEdit {
    /// Writes every normalized choice into the in-memory config.
    fn apply_to_config(&self, config: &mut AppConfig) {
        if let Some(enabled) = self.enabled {
            config.terminal_log_enabled = enabled;
        }
        if let Some(directory) = &self.directory {
            config.terminal_log_directory = directory.clone();
        }
        if let Some(format) = self.format {
            config.terminal_log_format = format.to_owned();
        }
        if let Some(template) = &self.name_template {
            config.terminal_log_name_template = template.clone();
        }
        if let Some(size) = self.max_file_size_mb {
            config.terminal_log_max_file_size_mb = size;
        }
        if let Some(compress) = self.compress {
            config.terminal_log_compress = compress;
        }
        if let Some(timestamps) = self.plain_timestamps {
            config.terminal_log_plain_timestamps = timestamps;
        }
        if let Some(record_input) = self.record_input {
            config.terminal_log_record_input = record_input;
        }
        if let Some(days) = self.retention_days {
            config.terminal_log_retention_days = days;
        }
        if let Some(total) = self.max_total_mb {
            config.terminal_log_max_total_mb = total;
        }
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        if let Some(enabled) = self.enabled {
            insert(fields, "terminal_log_enabled", &enabled)?;
        }
        if let Some(directory) = &self.directory {
            insert(fields, "terminal_log_directory", directory)?;
        }
        if let Some(format) = self.format {
            insert(fields, "terminal_log_format", format)?;
        }
        if let Some(template) = &self.name_template {
            insert(fields, "terminal_log_name_template", template)?;
        }
        if let Some(size) = self.max_file_size_mb {
            insert(fields, "terminal_log_max_file_size_mb", &size)?;
        }
        if let Some(compress) = self.compress {
            insert(fields, "terminal_log_compress", &compress)?;
        }
        if let Some(timestamps) = self.plain_timestamps {
            insert(fields, "terminal_log_plain_timestamps", &timestamps)?;
        }
        if let Some(record_input) = self.record_input {
            insert(fields, "terminal_log_record_input", &record_input)?;
        }
        if let Some(days) = self.retention_days {
            insert(fields, "terminal_log_retention_days", &days)?;
        }
        if let Some(total) = self.max_total_mb {
            insert(fields, "terminal_log_max_total_mb", &total)?;
        }
        Ok(())
    }
}

/// Updates the Logging settings in the shared file format, or creates a
/// complete first config, and returns the saved settings.
pub fn save_logging_settings(edit: &LoggingSettingsEdit) -> Result<AppConfig, String> {
    update_logging_settings(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Logging settings at `path` without touching any field the edit
/// leaves unset.
///
/// The merged settings are checked with the running manager's own rules before
/// anything is written, so a format, template or directory the log manager
/// would refuse is rejected without changing the file.
pub fn update_logging_settings(
    path: &Path,
    edit: &LoggingSettingsEdit,
) -> Result<AppConfig, String> {
    let _edit = super::edit::lock()?;
    let state = SessionLogState::default();
    update_logging_settings_with(&state, path, edit).map(|(config, _)| config)
}

/// Saves one Logging settings edit and applies it to the running log manager,
/// so existing and new sessions follow it without a restart.
///
/// A refused choice changes neither the file nor the manager. If the manager
/// rejects the written settings anyway, the file is put back and the previous
/// settings are re-applied where possible, so a failed save leaves neither side
/// on the refused value.
pub fn save_and_apply_logging_settings(
    log: &LogContext,
    edit: &LoggingSettingsEdit,
) -> Result<AppConfig, String> {
    update_and_apply_logging_settings(log, &ensure_config_dir()?.join("config.json"), edit)
}

/// [`save_and_apply_logging_settings`] at `path`, for a caller that keeps the
/// config file somewhere other than the standard location.
pub fn update_and_apply_logging_settings(
    log: &LogContext,
    path: &Path,
    edit: &LoggingSettingsEdit,
) -> Result<AppConfig, String> {
    let _edit = super::edit::lock()?;
    let (saved, previous) = update_logging_settings_with(&log.state, path, edit)?;
    if let Err(error) = log.state.apply_config(log, &saved) {
        // Keep the file and the running manager on the settings the manager
        // refused, so the next launch does not load a value this window could
        // not apply. The caller keeps its previous snapshot on the error.
        match restore(path, previous.as_deref()) {
            Ok(()) => {
                if let Ok(previous_config) = super::load_config_at(path) {
                    let _ = log.state.apply_config(log, &previous_config);
                }
                Err(error)
            }
            Err(restore_error) => Err(format!(
                "{error} The settings file could not be restored: {restore_error}"
            )),
        }
    } else {
        Ok(saved)
    }
}

/// Updates the Logging settings at `path`, checking the merged config with
/// `state`'s manager rules before writing it.
///
/// Returns the normalized settings and the file as it was before the write, so
/// a failed manager update can put it back.
fn update_logging_settings_with(
    state: &SessionLogState,
    path: &Path,
    edit: &LoggingSettingsEdit,
) -> Result<(AppConfig, Option<String>), String> {
    // A refused value must change neither the file nor the returned config, so
    // every choice is checked before the file is read.
    let resolved = edit.resolve()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => Some(content),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "Cannot read settings at '{}': {error}",
                path.display()
            ));
        }
    };
    let (mut config, mut fields) = match &previous {
        Some(content) => {
            let config = serde_json::from_str::<AppConfig>(content).map_err(|error| {
                format!(
                    "Repair the settings at '{}' before saving: {error}",
                    path.display()
                )
            })?;
            let fields: Fields = serde_json::from_str(content)
                .map_err(|error| format!("Cannot read settings fields: {error}"))?;
            (config, Some(fields))
        }
        None => (AppConfig::default(), None),
    };
    resolved.apply_to_config(&mut config);
    state.validate_config(&config)?;
    let normalized =
        super::app_config_normalize::normalize_loaded_config(&config).map_err(|error| {
            format!(
                "Cannot normalize the settings at '{}': {error}",
                path.display()
            )
        })?;
    match &mut fields {
        Some(fields) => {
            resolved.write_fields(fields)?;
            let bytes = serde_json::to_vec_pretty(fields).map_err(|error| error.to_string())?;
            atomic_write(path, bytes)?;
        }
        None => super::compatible_file::save_at(path, &config)?,
    }
    Ok((normalized, previous))
}

/// Puts the config file back the way it was before a write the running manager
/// then refused.
fn restore(path: &Path, previous: Option<&str>) -> Result<(), String> {
    match previous {
        Some(content) => atomic_write(path, content),
        None => match fs::remove_file(path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        },
    }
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

/// The format the page's choice means, or an error naming the choices when it
/// is not one of them.
fn normalize_format(value: &str) -> Result<&'static str, String> {
    LOG_FORMATS
        .into_iter()
        .find(|format| *format == value)
        .ok_or_else(|| {
            format!("The terminal log format '{value}' is not 'raw', 'plain' or 'both'.")
        })
}

/// The name template the page's choice means, trimmed, or an error when the log
/// manager cannot use it.
fn normalize_name_template(value: &str) -> Result<String, String> {
    let template = value.trim();
    if template.is_empty() {
        return Err("The terminal log file name cannot be empty.".to_string());
    }
    if template.chars().count() > MAX_NAME_TEMPLATE_CHARS {
        return Err(format!(
            "The terminal log file name is longer than {MAX_NAME_TEMPLATE_CHARS} characters."
        ));
    }
    if template_parts(template).count() > MAX_NAME_TEMPLATE_PARTS {
        return Err(format!(
            "The terminal log file name can have at most {MAX_FOLDER_DEPTH} folders."
        ));
    }
    Ok(template.to_owned())
}

/// The template's folders and file name; `/` and `\` both separate them and
/// empty parts are dropped, as the log manager does when it writes a file.
fn template_parts(template: &str) -> impl Iterator<Item = &str> {
    template
        .split(['/', '\\'])
        .filter(|part| !part.trim().is_empty())
}

#[cfg(test)]
mod tests;
