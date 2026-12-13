//! Behaviour tests for the Logging settings file writer.

use std::path::PathBuf;
use std::sync::Arc;

use super::*;
use crate::events::recording::RecordingEventSink;

fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("tterm-logging-{}", uuid::Uuid::new_v4()))
}

fn seeded(config: &AppConfig) -> (PathBuf, String) {
    let path = temp_path();
    let content = serde_json::to_string_pretty(config).expect("config serializes");
    fs::write(&path, &content).expect("seed config");
    (path, content)
}

fn log_context() -> (LogContext, Arc<SessionLogState>) {
    let state = Arc::new(SessionLogState::default());
    let context = LogContext {
        state: state.clone(),
        events: Arc::new(RecordingEventSink::default()),
    };
    (context, state)
}

fn every_field(directory: &Path) -> LoggingSettingsEdit {
    LoggingSettingsEdit {
        terminal_log_enabled: Some(true),
        terminal_log_directory: Some(directory.to_string_lossy().into_owned()),
        terminal_log_format: Some("plain".to_string()),
        terminal_log_name_template: Some("  {profile}/{date}  ".to_string()),
        terminal_log_max_file_size_mb: Some(128),
        terminal_log_compress: Some(true),
        terminal_log_plain_timestamps: Some(false),
        terminal_log_record_input: Some(false),
        record_input_confirmed: false,
        terminal_log_retention_days: Some(30),
        terminal_log_max_total_mb: Some(2_048),
    }
}

#[test]
fn saving_every_logging_field_keeps_unknown_settings() {
    let (path, content) = seeded(&AppConfig {
        font_size: 23,
        ..AppConfig::default()
    });
    let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
    let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
    fs::write(&path, &extended).expect("extend config");
    let directory = temp_dir();

    let saved = update_logging_settings(&path, &every_field(&directory)).expect("logging save");

    let on_disk = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&on_disk).expect("parse config fields");
    assert_eq!(fields["future"].get(), raw);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.font_size, 23);
    assert!(reloaded.terminal_log_enabled);
    assert_eq!(
        reloaded.terminal_log_directory,
        directory.to_string_lossy().as_ref()
    );
    assert_eq!(reloaded.terminal_log_format, "plain");
    assert_eq!(reloaded.terminal_log_name_template, "{profile}/{date}");
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 128);
    assert!(reloaded.terminal_log_compress);
    assert!(!reloaded.terminal_log_plain_timestamps);
    assert!(!reloaded.terminal_log_record_input);
    assert_eq!(reloaded.terminal_log_retention_days, 30);
    assert_eq!(reloaded.terminal_log_max_total_mb, 2_048);
    assert_eq!(saved.terminal_log_name_template, "{profile}/{date}");
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_missing_config_gets_a_complete_first_file() {
    let path = temp_path();
    let directory = temp_dir();

    let saved = update_logging_settings(&path, &every_field(&directory)).expect("first save");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.theme, AppConfig::default().theme);
    assert!(reloaded.terminal_log_enabled);
    assert_eq!(reloaded.terminal_log_format, "plain");
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 128);
    assert_eq!(saved.terminal_log_name_template, "{profile}/{date}");
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_partial_edit_keeps_every_other_logging_setting() {
    let directory = temp_dir();
    let (path, _) = seeded(&AppConfig {
        terminal_log_directory: directory.to_string_lossy().into_owned(),
        terminal_log_format: "raw".to_string(),
        terminal_log_name_template: "{host}".to_string(),
        terminal_log_max_file_size_mb: 64,
        terminal_log_retention_days: 7,
        font_size: 19,
        ..AppConfig::default()
    });

    update_logging_settings(
        &path,
        &LoggingSettingsEdit {
            terminal_log_compress: Some(true),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect("partial edit");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(reloaded.terminal_log_compress);
    assert_eq!(
        reloaded.terminal_log_directory,
        directory.to_string_lossy().as_ref()
    );
    assert_eq!(reloaded.terminal_log_format, "raw");
    assert_eq!(reloaded.terminal_log_name_template, "{host}");
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 64);
    assert_eq!(reloaded.terminal_log_retention_days, 7);
    assert_eq!(reloaded.font_size, 19);
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn enabling_input_recording_needs_confirmation() {
    let directory = temp_dir();
    let (path, content) = seeded(&AppConfig {
        terminal_log_directory: directory.to_string_lossy().into_owned(),
        terminal_log_max_file_size_mb: 64,
        ..AppConfig::default()
    });
    let edit = LoggingSettingsEdit {
        terminal_log_record_input: Some(true),
        terminal_log_max_file_size_mb: Some(256),
        ..LoggingSettingsEdit::default()
    };

    let error =
        update_logging_settings(&path, &edit).expect_err("unconfirmed input recording is refused");

    assert!(error.contains("confirmed"), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(!reloaded.terminal_log_record_input);
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 64);

    update_logging_settings(
        &path,
        &LoggingSettingsEdit {
            record_input_confirmed: true,
            ..edit
        },
    )
    .expect("confirmed input recording saves");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(reloaded.terminal_log_record_input);
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 256);

    update_logging_settings(
        &path,
        &LoggingSettingsEdit {
            terminal_log_record_input: Some(false),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect("turning input recording off needs no confirmation");
    assert!(
        !crate::config::load_config_at(&path)
            .expect("reload config")
            .terminal_log_record_input
    );
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn invalid_choices_are_refused_without_touching_the_file() {
    let long_name = "a".repeat(MAX_NAME_TEMPLATE_CHARS + 1);
    let edits = [
        LoggingSettingsEdit {
            terminal_log_format: Some("asciinema".to_string()),
            ..LoggingSettingsEdit::default()
        },
        LoggingSettingsEdit {
            terminal_log_name_template: Some("   ".to_string()),
            ..LoggingSettingsEdit::default()
        },
        LoggingSettingsEdit {
            terminal_log_name_template: Some(long_name),
            ..LoggingSettingsEdit::default()
        },
        LoggingSettingsEdit {
            terminal_log_name_template: Some("a/b/c/d/e/f/name".to_string()),
            ..LoggingSettingsEdit::default()
        },
    ];

    for edit in edits {
        let (path, content) = seeded(&AppConfig::default());
        update_logging_settings(&path, &edit).expect_err("invalid choice is refused");
        assert_eq!(fs::read_to_string(&path).expect("read config"), content);
        fs::remove_file(path).expect("remove config");
    }
}

#[test]
fn the_numeric_ranges_are_clamped() {
    let directory = temp_dir();
    let base = AppConfig {
        terminal_log_directory: directory.to_string_lossy().into_owned(),
        ..AppConfig::default()
    };

    let (path, _) = seeded(&base);
    update_logging_settings(
        &path,
        &LoggingSettingsEdit {
            terminal_log_max_file_size_mb: Some(0),
            terminal_log_retention_days: Some(TERMINAL_LOG_MAX_RETENTION_DAYS + 1),
            terminal_log_max_total_mb: Some(u32::MAX),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect("clamped edit");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 1);
    assert_eq!(
        reloaded.terminal_log_retention_days,
        TERMINAL_LOG_MAX_RETENTION_DAYS
    );
    assert_eq!(
        reloaded.terminal_log_max_total_mb,
        TERMINAL_LOG_MAX_TOTAL_MB
    );

    update_logging_settings(
        &path,
        &LoggingSettingsEdit {
            terminal_log_max_file_size_mb: Some(u32::MAX),
            terminal_log_retention_days: Some(0),
            terminal_log_max_total_mb: Some(0),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect("clamped edit");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.terminal_log_max_file_size_mb, 1_024);
    assert_eq!(reloaded.terminal_log_retention_days, 0);
    assert_eq!(reloaded.terminal_log_max_total_mb, 0);

    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn an_unreadable_config_is_not_overwritten_with_defaults() {
    let path = temp_path();
    for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
        fs::write(&path, damaged).expect("damaged config");
        let edit = LoggingSettingsEdit {
            terminal_log_enabled: Some(true),
            ..LoggingSettingsEdit::default()
        };
        assert!(update_logging_settings(&path, &edit).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
    }
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_refused_choice_applies_no_other_field() {
    let mut config = AppConfig::default();
    let before = serde_json::to_value(&config).expect("serialize config");

    assert!(
        LoggingSettingsEdit {
            terminal_log_max_file_size_mb: Some(256),
            terminal_log_format: Some("asciinema".to_string()),
            ..LoggingSettingsEdit::default()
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
fn applying_a_saved_edit_updates_the_running_manager() {
    let directory = temp_dir();
    let (path, _) = seeded(&AppConfig::default());
    let (log, state) = log_context();

    let saved = update_and_apply_logging_settings(
        &log,
        &path,
        &LoggingSettingsEdit {
            terminal_log_enabled: Some(true),
            terminal_log_directory: Some(directory.to_string_lossy().into_owned()),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect("save and apply");

    assert!(saved.terminal_log_enabled);
    let status = crate::session_log::get_terminal_log_status_service(log.clone(), state.clone())
        .expect("status");
    assert!(status.enabled);
    assert_eq!(status.directory, directory.to_string_lossy().as_ref());

    crate::session_log::shutdown(&state);
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}

#[test]
fn a_refused_edit_changes_neither_the_file_nor_the_running_manager() {
    let directory = temp_dir();
    let (path, content) = seeded(&AppConfig::default());
    let (log, state) = log_context();
    let baseline = AppConfig {
        terminal_log_directory: directory.to_string_lossy().into_owned(),
        ..AppConfig::default()
    };
    state
        .apply_config(&log, &baseline)
        .expect("baseline applies");

    let error = update_and_apply_logging_settings(
        &log,
        &path,
        &LoggingSettingsEdit {
            terminal_log_enabled: Some(true),
            terminal_log_directory: Some(directory.to_string_lossy().into_owned()),
            terminal_log_format: Some("asciinema".to_string()),
            ..LoggingSettingsEdit::default()
        },
    )
    .expect_err("invalid format is refused");

    assert!(error.contains("asciinema"), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    let status = crate::session_log::get_terminal_log_status_service(log.clone(), state.clone())
        .expect("status");
    assert!(!status.enabled);
    assert_eq!(status.directory, directory.to_string_lossy().as_ref());

    crate::session_log::shutdown(&state);
    fs::remove_file(path).expect("remove config");
    let _ = fs::remove_dir_all(directory);
}
