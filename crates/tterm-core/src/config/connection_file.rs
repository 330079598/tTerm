//! Persists one Connection settings edit without replacing other settings with
//! a snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. A damaged file is never overwritten with defaults, and a value the
//! page cannot show is refused before anything is written.

use std::{fs, io::ErrorKind, ops::RangeInclusive, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use tterm_terminal::sudo_prompt::is_valid_prompt_pattern;

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::{
    PREDICTIVE_ECHO_THRESHOLD_MAX_MS, PREDICTIVE_ECHO_THRESHOLD_MIN_MS, RECONNECT_MAX_ATTEMPTS_MAX,
    RECONNECT_MAX_ATTEMPTS_MIN,
};
use super::monitor_metrics::normalize_monitor_visible_metrics;
use super::paths::ensure_config_dir;

/// Accepted server monitor refresh intervals, in seconds.
pub const MONITOR_REFRESH_INTERVAL_RANGE: RangeInclusive<u16> = 1..=60;

/// The predictive echo modes the setting may store.
const PREDICTIVE_ECHO_MODES: [&str; 3] = ["auto", "always", "off"];

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields the Connection settings page edits, with `None` for a field the
/// edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConnectionSettingsEdit {
    /// Whether a dropped SSH session is re-established automatically.
    pub reconnect_enabled: Option<bool>,
    /// How many automatic reconnect attempts to make, clamped to
    /// `RECONNECT_MAX_ATTEMPTS_MIN..=RECONNECT_MAX_ATTEMPTS_MAX`.
    pub reconnect_max_attempts: Option<u32>,
    /// When typing shows before its echo: `"auto"`, `"always"` or `"off"`.
    pub predictive_echo: Option<String>,
    /// In `"auto"` mode, the round trip in milliseconds above which typing
    /// shows before its echo, clamped to
    /// `PREDICTIVE_ECHO_THRESHOLD_MIN_MS..=PREDICTIVE_ECHO_THRESHOLD_MAX_MS`.
    pub predictive_echo_threshold_ms: Option<u16>,
    /// Whether SSH sessions start with tTerm's shell integration.
    pub ssh_shell_integration: Option<bool>,
    /// Whether a ready session through jump hosts shows its route.
    pub show_jump_host_connection_info: Option<bool>,
    /// Whether the terminal shows a mark per character typed at a password
    /// prompt, as sudo's pwfeedback does.
    pub password_feedback: Option<bool>,
    /// Extra sudo password prompt patterns, as JavaScript regular expressions.
    pub sudo_prompt_patterns: Option<Vec<String>>,
    /// How often the server monitor samples the host, in seconds, clamped to
    /// [`MONITOR_REFRESH_INTERVAL_RANGE`].
    pub monitor_refresh_interval_secs: Option<u16>,
    /// The figures the server monitor bar shows, in their order.
    pub monitor_visible_metrics: Option<Vec<String>>,
}

/// The edit with every choice normalized, so the file and the in-memory config
/// cannot disagree about what a refused or out-of-range value means.
struct ResolvedEdit {
    reconnect_enabled: Option<bool>,
    reconnect_max_attempts: Option<u32>,
    predictive_echo: Option<&'static str>,
    predictive_echo_threshold_ms: Option<u16>,
    ssh_shell_integration: Option<bool>,
    show_jump_host_connection_info: Option<bool>,
    password_feedback: Option<bool>,
    sudo_prompt_patterns: Option<Vec<String>>,
    monitor_refresh_interval_secs: Option<u16>,
    monitor_visible_metrics: Option<Vec<String>>,
}

impl ConnectionSettingsEdit {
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
            reconnect_enabled: self.reconnect_enabled,
            reconnect_max_attempts: self.reconnect_max_attempts.map(|attempts| {
                attempts.clamp(RECONNECT_MAX_ATTEMPTS_MIN, RECONNECT_MAX_ATTEMPTS_MAX)
            }),
            predictive_echo: self
                .predictive_echo
                .as_deref()
                .map(normalize_predictive_echo)
                .transpose()?,
            predictive_echo_threshold_ms: self.predictive_echo_threshold_ms.map(|delay| {
                delay.clamp(
                    PREDICTIVE_ECHO_THRESHOLD_MIN_MS,
                    PREDICTIVE_ECHO_THRESHOLD_MAX_MS,
                )
            }),
            ssh_shell_integration: self.ssh_shell_integration,
            show_jump_host_connection_info: self.show_jump_host_connection_info,
            password_feedback: self.password_feedback,
            sudo_prompt_patterns: self
                .sudo_prompt_patterns
                .as_deref()
                .map(normalize_sudo_patterns)
                .transpose()?,
            monitor_refresh_interval_secs: self.monitor_refresh_interval_secs.map(|secs| {
                secs.clamp(
                    *MONITOR_REFRESH_INTERVAL_RANGE.start(),
                    *MONITOR_REFRESH_INTERVAL_RANGE.end(),
                )
            }),
            monitor_visible_metrics: self
                .monitor_visible_metrics
                .as_deref()
                .map(normalize_visible_metrics),
        })
    }
}

impl ResolvedEdit {
    /// Writes every normalized choice into the in-memory config.
    fn apply_to_config(&self, config: &mut AppConfig) {
        if let Some(enabled) = self.reconnect_enabled {
            config.reconnect_enabled = enabled;
        }
        if let Some(attempts) = self.reconnect_max_attempts {
            config.reconnect_max_attempts = attempts;
        }
        if let Some(mode) = self.predictive_echo {
            config.predictive_echo = mode.to_owned();
        }
        if let Some(delay) = self.predictive_echo_threshold_ms {
            config.predictive_echo_threshold_ms = delay;
        }
        if let Some(enabled) = self.ssh_shell_integration {
            config.ssh_shell_integration = enabled;
        }
        if let Some(show) = self.show_jump_host_connection_info {
            config.show_jump_host_connection_info = show;
        }
        if let Some(feedback) = self.password_feedback {
            config.password_feedback = feedback;
        }
        if let Some(patterns) = &self.sudo_prompt_patterns {
            config.sudo_prompt_patterns = patterns.clone();
        }
        if let Some(secs) = self.monitor_refresh_interval_secs {
            config.monitor_refresh_interval_secs = secs;
        }
        if let Some(metrics) = &self.monitor_visible_metrics {
            config.monitor_visible_metrics = metrics.clone();
        }
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        if let Some(enabled) = self.reconnect_enabled {
            insert(fields, "reconnect_enabled", &enabled)?;
        }
        if let Some(attempts) = self.reconnect_max_attempts {
            insert(fields, "reconnect_max_attempts", &attempts)?;
        }
        if let Some(mode) = self.predictive_echo {
            insert(fields, "predictive_echo", mode)?;
        }
        if let Some(delay) = self.predictive_echo_threshold_ms {
            insert(fields, "predictive_echo_threshold_ms", &delay)?;
        }
        if let Some(enabled) = self.ssh_shell_integration {
            insert(fields, "ssh_shell_integration", &enabled)?;
        }
        if let Some(show) = self.show_jump_host_connection_info {
            insert(fields, "show_jump_host_connection_info", &show)?;
        }
        if let Some(feedback) = self.password_feedback {
            insert(fields, "password_feedback", &feedback)?;
        }
        if let Some(patterns) = &self.sudo_prompt_patterns {
            insert(fields, "sudo_prompt_patterns", patterns)?;
        }
        if let Some(secs) = self.monitor_refresh_interval_secs {
            insert(fields, "monitor_refresh_interval_secs", &secs)?;
        }
        if let Some(metrics) = &self.monitor_visible_metrics {
            insert(fields, "monitor_visible_metrics", metrics)?;
        }
        Ok(())
    }
}

/// Updates the Connection settings in the shared file format, or creates a
/// complete first config, and returns the saved settings.
pub fn save_connection_settings(edit: &ConnectionSettingsEdit) -> Result<AppConfig, String> {
    update_connection_settings(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Connection settings at `path` without touching any field the
/// edit leaves unset.
pub fn update_connection_settings(
    path: &Path,
    edit: &ConnectionSettingsEdit,
) -> Result<AppConfig, String> {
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

/// The predictive echo mode the page's choice means, or an error naming the
/// choices when it is not one of them.
fn normalize_predictive_echo(value: &str) -> Result<&'static str, String> {
    PREDICTIVE_ECHO_MODES
        .into_iter()
        .find(|mode| *mode == value)
        .ok_or_else(|| {
            format!("The predictive echo mode '{value}' is not 'auto', 'always' or 'off'.")
        })
}

/// The prompt patterns an edit stores: each trimmed, blanks dropped, and every
/// remaining one compiled so the terminal never meets a pattern it cannot match.
fn normalize_sudo_patterns(patterns: &[String]) -> Result<Vec<String>, String> {
    let mut normalized = Vec::with_capacity(patterns.len());
    for pattern in patterns {
        let pattern = pattern.trim();
        if pattern.is_empty() {
            continue;
        }
        if !is_valid_prompt_pattern(pattern) {
            return Err(format!(
                "The sudo prompt pattern '{pattern}' is not a valid regular expression."
            ));
        }
        normalized.push(pattern.to_owned());
    }
    Ok(normalized)
}

/// The metrics an edit stores: known ids in order, once each, with the
/// defaults when the edit would show nothing.
fn normalize_visible_metrics(metrics: &[String]) -> Vec<String> {
    normalize_monitor_visible_metrics(Some(metrics))
        .into_iter()
        .map(|metric| metric.as_str().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::monitor_metrics::DEFAULT_MONITOR_VISIBLE_METRICS;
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

    fn stored(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn default_metrics() -> Vec<String> {
        DEFAULT_MONITOR_VISIBLE_METRICS
            .iter()
            .map(|metric| metric.as_str().to_owned())
            .collect()
    }

    fn every_field() -> ConnectionSettingsEdit {
        ConnectionSettingsEdit {
            reconnect_enabled: Some(false),
            reconnect_max_attempts: Some(7),
            predictive_echo: Some("always".to_string()),
            predictive_echo_threshold_ms: Some(120),
            ssh_shell_integration: Some(false),
            show_jump_host_connection_info: Some(false),
            password_feedback: Some(true),
            sudo_prompt_patterns: Some(stored(&["^\\[sudo\\] ", "  ", "password:$"])),
            monitor_refresh_interval_secs: Some(3),
            monitor_visible_metrics: Some(stored(&["uptime", "cpu", "cpu", "bogus"])),
        }
    }

    #[test]
    fn saving_every_connection_field_keeps_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 23,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        let saved = update_connection_settings(&path, &every_field()).expect("connection save");

        let on_disk = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&on_disk).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.font_size, 23);
        assert!(!reloaded.reconnect_enabled);
        assert_eq!(reloaded.reconnect_max_attempts, 7);
        assert_eq!(reloaded.predictive_echo, "always");
        assert_eq!(reloaded.predictive_echo_threshold_ms, 120);
        assert!(!reloaded.ssh_shell_integration);
        assert!(!reloaded.show_jump_host_connection_info);
        assert!(reloaded.password_feedback);
        assert_eq!(
            reloaded.sudo_prompt_patterns,
            stored(&["^\\[sudo\\]", "password:$"])
        );
        assert_eq!(reloaded.monitor_refresh_interval_secs, 3);
        assert_eq!(saved.monitor_visible_metrics, stored(&["uptime", "cpu"]));
        assert_eq!(reloaded.monitor_visible_metrics, stored(&["uptime", "cpu"]));
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        let saved = update_connection_settings(&path, &every_field()).expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        assert_eq!(reloaded.predictive_echo, "always");
        assert_eq!(saved.predictive_echo, "always");
        assert_eq!(reloaded.monitor_visible_metrics, stored(&["uptime", "cpu"]));
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_numeric_ranges_are_clamped() {
        for (asked, expected) in [
            (0_u32, RECONNECT_MAX_ATTEMPTS_MIN),
            (1, 1),
            (99, 99),
            (100, RECONNECT_MAX_ATTEMPTS_MAX),
            (u32::MAX, RECONNECT_MAX_ATTEMPTS_MAX),
        ] {
            let (path, _) = seeded(&AppConfig::default());
            update_connection_settings(
                &path,
                &ConnectionSettingsEdit {
                    reconnect_max_attempts: Some(asked),
                    ..ConnectionSettingsEdit::default()
                },
            )
            .expect("clamped edit");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(reloaded.reconnect_max_attempts, expected, "asked {asked}");
            fs::remove_file(path).expect("remove config");
        }

        for (asked, expected) in [
            (0_u16, PREDICTIVE_ECHO_THRESHOLD_MIN_MS),
            (10, 10),
            (2_000, 2_000),
            (2_001, PREDICTIVE_ECHO_THRESHOLD_MAX_MS),
            (u16::MAX, PREDICTIVE_ECHO_THRESHOLD_MAX_MS),
        ] {
            let (path, _) = seeded(&AppConfig::default());
            update_connection_settings(
                &path,
                &ConnectionSettingsEdit {
                    predictive_echo_threshold_ms: Some(asked),
                    ..ConnectionSettingsEdit::default()
                },
            )
            .expect("clamped edit");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(
                reloaded.predictive_echo_threshold_ms, expected,
                "asked {asked}"
            );
            fs::remove_file(path).expect("remove config");
        }

        for (asked, expected) in [
            (0_u16, *MONITOR_REFRESH_INTERVAL_RANGE.start()),
            (1, 1),
            (60, 60),
            (61, *MONITOR_REFRESH_INTERVAL_RANGE.end()),
            (u16::MAX, *MONITOR_REFRESH_INTERVAL_RANGE.end()),
        ] {
            let (path, _) = seeded(&AppConfig::default());
            update_connection_settings(
                &path,
                &ConnectionSettingsEdit {
                    monitor_refresh_interval_secs: Some(asked),
                    ..ConnectionSettingsEdit::default()
                },
            )
            .expect("clamped edit");

            let reloaded = crate::config::load_config_at(&path).expect("reload config");
            assert_eq!(
                reloaded.monitor_refresh_interval_secs, expected,
                "asked {asked}"
            );
            fs::remove_file(path).expect("remove config");
        }
    }

    #[test]
    fn an_unknown_predictive_echo_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = update_connection_settings(
            &path,
            &ConnectionSettingsEdit {
                predictive_echo: Some("sometimes".to_string()),
                ..ConnectionSettingsEdit::default()
            },
        )
        .expect_err("an unknown mode is refused");

        assert!(error.contains("sometimes"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_invalid_sudo_pattern_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = update_connection_settings(
            &path,
            &ConnectionSettingsEdit {
                sudo_prompt_patterns: Some(stored(&["^\\[sudo\\] ", "([unclosed"])),
                ..ConnectionSettingsEdit::default()
            },
        )
        .expect_err("an invalid pattern is refused");

        assert!(error.contains("([unclosed"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_prompt_patterns_are_trimmed_and_blanks_dropped() {
        let (path, _) = seeded(&AppConfig::default());

        update_connection_settings(
            &path,
            &ConnectionSettingsEdit {
                sudo_prompt_patterns: Some(stored(&["  password:$  ", "", "   "])),
                ..ConnectionSettingsEdit::default()
            },
        )
        .expect("patterns save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.sudo_prompt_patterns, stored(&["password:$"]));
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_visible_metrics_keep_at_least_one_metric() {
        let (path, _) = seeded(&AppConfig::default());

        update_connection_settings(
            &path,
            &ConnectionSettingsEdit {
                monitor_visible_metrics: Some(Vec::new()),
                ..ConnectionSettingsEdit::default()
            },
        )
        .expect("metrics save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.monitor_visible_metrics, default_metrics());
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_metric_is_dropped_from_the_stored_choice() {
        let (path, _) = seeded(&AppConfig::default());

        update_connection_settings(
            &path,
            &ConnectionSettingsEdit {
                monitor_visible_metrics: Some(stored(&["disk", "future", "disk", "cpu"])),
                ..ConnectionSettingsEdit::default()
            },
        )
        .expect("metrics save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.monitor_visible_metrics, stored(&["disk", "cpu"]));
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("damaged config");
            let edit = ConnectionSettingsEdit {
                reconnect_enabled: Some(true),
                ..ConnectionSettingsEdit::default()
            };
            assert!(update_connection_settings(&path, &edit).is_err());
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

        ConnectionSettingsEdit::default()
            .apply_to_config(&mut config)
            .expect("empty edit");

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }

    #[test]
    fn a_refused_choice_applies_no_other_field() {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(
            ConnectionSettingsEdit {
                reconnect_enabled: Some(true),
                predictive_echo: Some("sometimes".to_string()),
                ..ConnectionSettingsEdit::default()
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
