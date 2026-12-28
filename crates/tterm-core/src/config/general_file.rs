//! Persists a General settings edit without replacing other settings with a
//! snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. A damaged file is never overwritten with defaults.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::atomic::atomic_write;
use super::limits::{
    MAX_BANDWIDTH_LIMIT_KIB, SFTP_DELETE_COMMAND_THRESHOLD_RANGE,
    SFTP_MAX_CONCURRENT_TRANSFERS_RANGE, SFTP_TRANSFER_PARALLELISM_RANGE,
};
use super::paths::ensure_config_dir;
use crate::config::sftp_start_directory::{SftpStartDirectory, normalize_sftp_start_directory};
use crate::i18n::language::Language;
use crate::sftp::view::transfer::TransferDirectionPreference;
use tterm_terminal::js_text::js_trim;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields the General settings page edits, with `None` for a field the
/// edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GeneralSettingsEdit {
    /// The language the interface and the catalogue run in.
    pub language: Option<Language>,
    /// Which sessions a restart reopens: `"active"` for the profiles that had
    /// a tab open, or `"all"` for every saved connection.
    pub startup_session_restore_mode: Option<String>,
    /// Whether a restart shows each terminal tab's content from before.
    pub restore_terminal_content: Option<bool>,
    /// Whether a restart continues the AI agent sessions a tab was running.
    pub resume_agent_sessions: Option<bool>,
    /// Where the SFTP drawer first opens: `"home"`, `"last"` or `"terminal"`.
    pub sftp_start_directory: Option<String>,
    /// Whether pasting files into the SFTP drawer uploads them.
    pub sftp_paste_upload_enabled: Option<bool>,
    /// What a saved change to a file opened in another program does: `"ask"`
    /// before uploading it, or `"auto"` at once.
    pub sftp_external_upload: Option<String>,
    /// The number of SFTP channels a tab's transfers share, clamped to
    /// [`SFTP_TRANSFER_PARALLELISM_RANGE`].
    pub sftp_transfer_parallelism: Option<u16>,
    /// Maximum concurrent SFTP file transfers per tab, clamped to
    /// [`SFTP_MAX_CONCURRENT_TRANSFERS_RANGE`].
    pub sftp_max_concurrent_transfers: Option<u16>,
    /// Preferred queued transfer direction (`"balanced"`, `"upload_first"`, or
    /// `"download_first"`).
    pub sftp_transfer_direction_preference: Option<String>,
    /// The combined upload cap in KiB/s, clamped to
    /// `0..=MAX_BANDWIDTH_LIMIT_KIB`; 0 is unlimited.
    pub sftp_upload_limit_kib: Option<u32>,
    /// The combined download cap in KiB/s, clamped to
    /// `0..=MAX_BANDWIDTH_LIMIT_KIB`; 0 is unlimited.
    pub sftp_download_limit_kib: Option<u32>,
    /// How many queued deletes an SFTP delete sends as one recursive server
    /// command, clamped to [`SFTP_DELETE_COMMAND_THRESHOLD_RANGE`].
    pub sftp_delete_command_threshold: Option<u32>,
    /// The program that opens an SFTP file for editing, trimmed; empty means
    /// the operating system's default.
    pub sftp_external_editor: Option<String>,
    /// Whether terminal output is scanned for `rz`/`sz` triggers.
    pub zmodem_auto_detect_enabled: Option<bool>,
    /// Where auto-detected ZMODEM downloads are saved, trimmed; empty means
    /// the platform's Downloads folder.
    pub zmodem_download_directory: Option<String>,
    /// What a hidden window does: `"throttle"`, `"disabled"` or `"suspend"`.
    pub background_throttling: Option<String>,
    /// Whether the tray icon animates while an agent works or waits.
    pub tray_agent_animation: Option<bool>,
}

impl GeneralSettingsEdit {
    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// Every choice is checked before any field is applied, so a refused value
    /// cannot leave a half-applied edit.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        let start_directory = self
            .sftp_start_directory
            .as_deref()
            .map(normalize_start_directory)
            .transpose()?;
        if let Some(language) = self.language {
            config.language = language.code().to_owned();
        }
        if let Some(mode) = self.startup_session_restore_mode.as_deref() {
            config.startup_session_restore_mode = normalize_restore_mode(mode).to_owned();
        }
        if let Some(restore) = self.restore_terminal_content {
            config.restore_terminal_content = restore;
        }
        if let Some(resume) = self.resume_agent_sessions {
            config.resume_agent_sessions = resume;
        }
        if let Some(directory) = start_directory {
            config.sftp_start_directory = directory.to_owned();
        }
        if let Some(paste) = self.sftp_paste_upload_enabled {
            config.sftp_paste_upload_enabled = paste;
        }
        if let Some(upload) = self.sftp_external_upload.as_deref() {
            config.sftp_external_upload = normalize_external_upload(upload).to_owned();
        }
        if let Some(parallelism) = self.sftp_transfer_parallelism {
            config.sftp_transfer_parallelism = clamp_parallelism(parallelism);
        }
        if let Some(max_concurrent) = self.sftp_max_concurrent_transfers {
            config.sftp_max_concurrent_transfers = clamp_max_concurrent_transfers(max_concurrent);
        }
        if let Some(preference) = self.sftp_transfer_direction_preference.as_deref() {
            config.sftp_transfer_direction_preference =
                TransferDirectionPreference::from_config_str(preference)
                    .as_config_str()
                    .to_owned();
        }
        if let Some(limit) = self.sftp_upload_limit_kib {
            config.sftp_upload_limit_kib = clamp_bandwidth_limit(limit);
        }
        if let Some(limit) = self.sftp_download_limit_kib {
            config.sftp_download_limit_kib = clamp_bandwidth_limit(limit);
        }
        if let Some(threshold) = self.sftp_delete_command_threshold {
            config.sftp_delete_command_threshold = clamp_delete_command_threshold(threshold);
        }
        if let Some(editor) = self.sftp_external_editor.as_deref() {
            config.sftp_external_editor = js_trim(editor).to_owned();
        }
        if let Some(auto_detect) = self.zmodem_auto_detect_enabled {
            config.zmodem_auto_detect_enabled = auto_detect;
        }
        if let Some(directory) = self.zmodem_download_directory.as_deref() {
            config.zmodem_download_directory = js_trim(directory).to_owned();
        }
        if let Some(throttling) = self.background_throttling.as_deref() {
            config.background_throttling = normalize_background_throttling(throttling).to_owned();
        }
        if let Some(animated) = self.tray_agent_animation {
            config.tray_agent_animation = animated;
        }
        Ok(())
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        let start_directory = self
            .sftp_start_directory
            .as_deref()
            .map(normalize_start_directory)
            .transpose()?;
        if let Some(language) = self.language {
            insert(fields, "language", language.code())?;
        }
        if let Some(mode) = self.startup_session_restore_mode.as_deref() {
            insert(
                fields,
                "startup_session_restore_mode",
                normalize_restore_mode(mode),
            )?;
        }
        if let Some(restore) = self.restore_terminal_content {
            insert(fields, "restore_terminal_content", &restore)?;
        }
        if let Some(resume) = self.resume_agent_sessions {
            insert(fields, "resume_agent_sessions", &resume)?;
        }
        if let Some(directory) = start_directory {
            insert(fields, "sftp_start_directory", directory)?;
        }
        if let Some(paste) = self.sftp_paste_upload_enabled {
            insert(fields, "sftp_paste_upload_enabled", &paste)?;
        }
        if let Some(upload) = self.sftp_external_upload.as_deref() {
            insert(
                fields,
                "sftp_external_upload",
                normalize_external_upload(upload),
            )?;
        }
        if let Some(parallelism) = self.sftp_transfer_parallelism {
            insert(
                fields,
                "sftp_transfer_parallelism",
                &clamp_parallelism(parallelism),
            )?;
        }
        if let Some(max_concurrent) = self.sftp_max_concurrent_transfers {
            insert(
                fields,
                "sftp_max_concurrent_transfers",
                &clamp_max_concurrent_transfers(max_concurrent),
            )?;
        }
        if let Some(preference) = self.sftp_transfer_direction_preference.as_deref() {
            insert(
                fields,
                "sftp_transfer_direction_preference",
                TransferDirectionPreference::from_config_str(preference).as_config_str(),
            )?;
        }
        if let Some(limit) = self.sftp_upload_limit_kib {
            insert(
                fields,
                "sftp_upload_limit_kib",
                &clamp_bandwidth_limit(limit),
            )?;
        }
        if let Some(limit) = self.sftp_download_limit_kib {
            insert(
                fields,
                "sftp_download_limit_kib",
                &clamp_bandwidth_limit(limit),
            )?;
        }
        if let Some(threshold) = self.sftp_delete_command_threshold {
            insert(
                fields,
                "sftp_delete_command_threshold",
                &clamp_delete_command_threshold(threshold),
            )?;
        }
        if let Some(editor) = self.sftp_external_editor.as_deref() {
            insert(fields, "sftp_external_editor", js_trim(editor))?;
        }
        if let Some(auto_detect) = self.zmodem_auto_detect_enabled {
            insert(fields, "zmodem_auto_detect_enabled", &auto_detect)?;
        }
        if let Some(directory) = self.zmodem_download_directory.as_deref() {
            insert(fields, "zmodem_download_directory", js_trim(directory))?;
        }
        if let Some(throttling) = self.background_throttling.as_deref() {
            insert(
                fields,
                "background_throttling",
                normalize_background_throttling(throttling),
            )?;
        }
        if let Some(animated) = self.tray_agent_animation {
            insert(fields, "tray_agent_animation", &animated)?;
        }
        Ok(())
    }
}

/// Updates the General settings in the shared file format, or creates a
/// complete first config.
pub fn save_general_settings(edit: &GeneralSettingsEdit) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), edit)
}

pub(super) fn save_at(path: &Path, edit: &GeneralSettingsEdit) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            edit.apply_to_config(&mut config)?;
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
    let mut fields: Fields = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    edit.write_fields(&mut fields)?;
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    atomic_write(path, bytes)
}

/// Saves the language choice alone, keeping the rest of the file as it is.
pub fn save_language(language: Language) -> Result<(), String> {
    save_general_settings(&GeneralSettingsEdit {
        language: Some(language),
        ..GeneralSettingsEdit::default()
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

/// The background throttling mode the page's choice means: only a mode this
/// version knows is stored, and anything else throttles background tabs.
fn normalize_background_throttling(value: &str) -> &'static str {
    match value {
        "disabled" => "disabled",
        "suspend" => "suspend",
        _ => "throttle",
    }
}

/// The restore mode the page's choice means: only `"active"` reopens the tabs
/// that were open, and anything else restores every saved connection.
fn normalize_restore_mode(value: &str) -> &'static str {
    if value == "active" { "active" } else { "all" }
}

/// The external-upload mode the page's choice means: only `"auto"` uploads at
/// once, and anything else asks first.
fn normalize_external_upload(value: &str) -> &'static str {
    if value == "auto" { "auto" } else { "ask" }
}

/// The transfer channel count an edit asks for, kept within the accepted
/// range so a stored value the page cannot show never reaches the engine.
fn clamp_parallelism(value: u16) -> u16 {
    value.clamp(
        *SFTP_TRANSFER_PARALLELISM_RANGE.start(),
        *SFTP_TRANSFER_PARALLELISM_RANGE.end(),
    )
}

fn clamp_max_concurrent_transfers(value: u16) -> u16 {
    value.clamp(
        *SFTP_MAX_CONCURRENT_TRANSFERS_RANGE.start(),
        *SFTP_MAX_CONCURRENT_TRANSFERS_RANGE.end(),
    )
}

/// The bandwidth cap an edit asks for, kept within the supported maximum.
fn clamp_bandwidth_limit(value: u32) -> u32 {
    value.min(MAX_BANDWIDTH_LIMIT_KIB)
}

/// The delete queue size an edit asks for, kept within the accepted range so a
/// stored value the page cannot show never reaches the engine.
fn clamp_delete_command_threshold(value: u32) -> u32 {
    value.clamp(
        *SFTP_DELETE_COMMAND_THRESHOLD_RANGE.start(),
        *SFTP_DELETE_COMMAND_THRESHOLD_RANGE.end(),
    )
}

/// The stored start directory for `value`, or an error naming the choices.
fn normalize_start_directory(value: &str) -> Result<&'static str, String> {
    normalize_sftp_start_directory(Some(value))
        .map(SftpStartDirectory::as_str)
        .ok_or_else(|| {
            format!("The SFTP start directory '{value}' is not 'home', 'last' or 'terminal'.")
        })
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

    #[test]
    fn saving_the_language_keeps_unrelated_and_unknown_settings() {
        let config = AppConfig {
            font_size: 24,
            scrollback_lines: 4321,
            ..AppConfig::default()
        };
        let (path, content) = seeded(&config);
        let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        save_at(
            &path,
            &GeneralSettingsEdit {
                language: Some(Language::Zh),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("language save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.language, "zh");
        assert_eq!(reloaded.font_size, 24);
        assert_eq!(reloaded.scrollback_lines, 4321);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn saving_every_general_field_keeps_unknown_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 23,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        save_at(
            &path,
            &GeneralSettingsEdit {
                language: Some(Language::En),
                startup_session_restore_mode: Some("active".to_string()),
                restore_terminal_content: Some(false),
                resume_agent_sessions: Some(false),
                sftp_start_directory: Some("last".to_string()),
                sftp_paste_upload_enabled: Some(true),
                sftp_external_upload: Some("auto".to_string()),
                sftp_transfer_parallelism: Some(8),
                sftp_max_concurrent_transfers: Some(4),
                sftp_transfer_direction_preference: Some("upload_first".to_string()),
                sftp_upload_limit_kib: Some(512),
                sftp_download_limit_kib: Some(0),
                sftp_delete_command_threshold: Some(400),
                sftp_external_editor: Some("  code --wait  ".to_string()),
                zmodem_auto_detect_enabled: Some(false),
                zmodem_download_directory: Some("  /tmp/zmodem  ".to_string()),
                background_throttling: Some("suspend".to_string()),
                tray_agent_animation: Some(false),
            },
        )
        .expect("general save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert!(!reloaded.tray_agent_animation);
        assert_eq!(reloaded.language, "en");
        assert_eq!(reloaded.startup_session_restore_mode, "active");
        assert!(!reloaded.restore_terminal_content);
        assert!(!reloaded.resume_agent_sessions);
        assert_eq!(reloaded.sftp_start_directory, "last");
        assert!(reloaded.sftp_paste_upload_enabled);
        assert_eq!(reloaded.sftp_external_upload, "auto");
        assert_eq!(reloaded.sftp_transfer_parallelism, 8);
        assert_eq!(reloaded.sftp_max_concurrent_transfers, 4);
        assert_eq!(reloaded.sftp_transfer_direction_preference, "upload_first");
        assert_eq!(reloaded.sftp_upload_limit_kib, 512);
        assert_eq!(reloaded.sftp_download_limit_kib, 0);
        assert_eq!(reloaded.sftp_delete_command_threshold, 400);
        assert_eq!(reloaded.sftp_external_editor, "code --wait");
        assert!(!reloaded.zmodem_auto_detect_enabled);
        assert_eq!(reloaded.zmodem_download_directory, "/tmp/zmodem");
        assert_eq!(reloaded.background_throttling, "suspend");
        assert_eq!(reloaded.font_size, 23);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_zmodem_and_editor_settings_keep_their_text_trimmed() {
        let mut config = AppConfig::default();

        GeneralSettingsEdit {
            sftp_external_editor: Some("  code  ".to_string()),
            zmodem_download_directory: Some("  /tmp/zmodem  ".to_string()),
            ..GeneralSettingsEdit::default()
        }
        .apply_to_config(&mut config)
        .expect("text edit");

        assert_eq!(config.sftp_external_editor, "code");
        assert_eq!(config.zmodem_download_directory, "/tmp/zmodem");
    }

    #[test]
    fn every_background_throttling_mode_is_stored_and_unknown_ones_throttle() {
        for (asked, expected) in [
            ("throttle", "throttle"),
            ("disabled", "disabled"),
            ("suspend", "suspend"),
            ("never", "throttle"),
            ("", "throttle"),
        ] {
            let mut config = AppConfig::default();
            GeneralSettingsEdit {
                background_throttling: Some(asked.to_string()),
                ..GeneralSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .expect("throttling edit");

            assert_eq!(config.background_throttling, expected, "asked '{asked}'");
        }
    }

    #[test]
    fn saving_the_zmodem_settings_keeps_unrelated_settings() {
        let (path, content) = seeded(&AppConfig {
            font_size: 21,
            ..AppConfig::default()
        });
        let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        save_at(
            &path,
            &GeneralSettingsEdit {
                zmodem_auto_detect_enabled: Some(false),
                zmodem_download_directory: Some(" /tmp/zmodem ".to_string()),
                background_throttling: Some("disabled".to_string()),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("zmodem save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        assert_eq!(
            fields["zmodem_download_directory"].get(),
            r#""/tmp/zmodem""#
        );
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert!(!reloaded.zmodem_auto_detect_enabled);
        assert_eq!(reloaded.zmodem_download_directory, "/tmp/zmodem");
        assert_eq!(reloaded.background_throttling, "disabled");
        assert_eq!(reloaded.font_size, 21);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn unknown_choices_fall_back_to_the_stored_defaults() {
        let (path, _) = seeded(&AppConfig::default());

        save_at(
            &path,
            &GeneralSettingsEdit {
                startup_session_restore_mode: Some("some-future-mode".to_string()),
                sftp_start_directory: Some("terminal".to_string()),
                sftp_external_upload: Some("never".to_string()),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("general save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.startup_session_restore_mode, "all");
        assert_eq!(reloaded.sftp_start_directory, "terminal");
        assert_eq!(reloaded.sftp_external_upload, "ask");
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unknown_start_directory_is_refused_without_touching_the_file() {
        let (path, content) = seeded(&AppConfig::default());

        let error = save_at(
            &path,
            &GeneralSettingsEdit {
                language: Some(Language::Zh),
                sftp_start_directory: Some("cwd".to_string()),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect_err("an unknown start directory is refused");

        assert!(error.contains("cwd"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_unreadable_config_is_not_overwritten_with_defaults() {
        let path = temp_path();
        for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
            fs::write(&path, damaged).expect("damaged config");
            let edit = GeneralSettingsEdit {
                language: Some(Language::En),
                ..GeneralSettingsEdit::default()
            };
            assert!(save_at(&path, &edit).is_err());
            assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
        }
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn a_missing_config_gets_a_complete_first_file() {
        let path = temp_path();

        save_at(
            &path,
            &GeneralSettingsEdit {
                language: Some(Language::Zh),
                sftp_start_directory: Some("home".to_string()),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("first save");

        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.language, "zh");
        assert_eq!(reloaded.sftp_start_directory, "home");
        assert_eq!(reloaded.theme, AppConfig::default().theme);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn an_edit_that_sets_no_field_leaves_the_config_alone() {
        let mut config = AppConfig {
            font_size: 19,
            ..AppConfig::default()
        };
        let before = serde_json::to_value(&config).expect("serialize config");

        GeneralSettingsEdit::default()
            .apply_to_config(&mut config)
            .expect("empty edit");

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }

    #[test]
    fn a_refused_start_directory_applies_no_other_field() {
        let mut config = AppConfig::default();
        let before = serde_json::to_value(&config).expect("serialize config");

        assert!(
            GeneralSettingsEdit {
                language: Some(Language::Zh),
                sftp_start_directory: Some("cwd".to_string()),
                ..GeneralSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .is_err()
        );

        assert_eq!(
            serde_json::to_value(&config).expect("serialize config"),
            before
        );
    }

    #[test]
    fn the_transfer_channel_count_is_clamped() {
        for (asked, expected) in [
            (0_u16, 1_u16),
            (1, 1),
            (8, 8),
            (16, 16),
            (99, 16),
            (u16::MAX, 16),
        ] {
            let mut config = AppConfig::default();
            GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(asked),
                ..GeneralSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .expect("clamped edit");

            assert_eq!(config.sftp_transfer_parallelism, expected, "asked {asked}");
        }
    }

    #[test]
    fn the_bandwidth_limits_are_clamped() {
        let cases = [
            (0_u32, 0_u32),
            (512, 512),
            (MAX_BANDWIDTH_LIMIT_KIB, MAX_BANDWIDTH_LIMIT_KIB),
            (MAX_BANDWIDTH_LIMIT_KIB + 1, MAX_BANDWIDTH_LIMIT_KIB),
            (u32::MAX, MAX_BANDWIDTH_LIMIT_KIB),
        ];
        for (asked, expected) in cases {
            let mut config = AppConfig::default();
            GeneralSettingsEdit {
                sftp_upload_limit_kib: Some(asked),
                sftp_download_limit_kib: Some(asked),
                ..GeneralSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .expect("clamped edit");

            assert_eq!(config.sftp_upload_limit_kib, expected, "asked {asked}");
            assert_eq!(config.sftp_download_limit_kib, expected, "asked {asked}");
        }
    }

    #[test]
    fn saving_the_transfer_settings_keeps_unknown_settings() {
        let (path, content) = seeded(&AppConfig::default());
        let raw = r#"{"nested":[1.2300e+05,123456789012345678901234567890]}"#;
        let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
        fs::write(&path, &extended).expect("extend config");

        save_at(
            &path,
            &GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(99),
                sftp_upload_limit_kib: Some(MAX_BANDWIDTH_LIMIT_KIB + 1),
                sftp_download_limit_kib: Some(256),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("transfer save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["future"].get(), raw);
        assert_eq!(fields["sftp_transfer_parallelism"].get(), "16");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.sftp_transfer_parallelism, 16);
        assert_eq!(reloaded.sftp_upload_limit_kib, MAX_BANDWIDTH_LIMIT_KIB);
        assert_eq!(reloaded.sftp_download_limit_kib, 256);
        fs::remove_file(path).expect("remove config");
    }

    #[test]
    fn the_delete_command_threshold_is_clamped() {
        for (asked, expected) in [
            (0_u32, 1_u32),
            (300, 300),
            (10_000, 10_000),
            (20_000, 10_000),
            (u32::MAX, 10_000),
        ] {
            let mut config = AppConfig::default();
            GeneralSettingsEdit {
                sftp_delete_command_threshold: Some(asked),
                ..GeneralSettingsEdit::default()
            }
            .apply_to_config(&mut config)
            .expect("clamped edit");

            assert_eq!(
                config.sftp_delete_command_threshold, expected,
                "asked {asked}"
            );
        }
    }

    #[test]
    fn saving_the_delete_command_threshold_round_trips() {
        let (path, _) = seeded(&AppConfig::default());

        save_at(
            &path,
            &GeneralSettingsEdit {
                sftp_delete_command_threshold: Some(500),
                ..GeneralSettingsEdit::default()
            },
        )
        .expect("threshold save");

        let saved = fs::read_to_string(&path).expect("read config");
        let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
        assert_eq!(fields["sftp_delete_command_threshold"].get(), "500");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.sftp_delete_command_threshold, 500);
        fs::remove_file(path).expect("remove config");
    }
}
