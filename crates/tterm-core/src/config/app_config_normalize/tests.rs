use super::*;
use crate::workspace::tab_settings::normalize_tab_settings;
use serde_json::json;

#[test]
fn numeric_settings_follow_js_rounding_and_limits() {
    for value in [None, Some(f64::INFINITY), Some(f64::NAN)] {
        assert_eq!(normalize_ui_scale_percent(value), 100);
        assert_eq!(normalize_terminal_line_height(value), 1.0);
    }
    assert_eq!(normalize_ui_scale_percent(Some(85.0)), 90);
    assert_eq!(normalize_ui_scale_percent(Some(550.0)), 200);
    assert_eq!(normalize_terminal_line_height(Some(1.236)), 1.24);
    assert_eq!(normalize_terminal_line_height(Some(f64::MAX)), 2.0);
}

#[test]
fn tab_conversion_preserves_persisted_shapes() {
    let root = json!({"type":"split","orientation":"horizontal","children":[{"type":"pane"},{"type":"pane"}],"sizes":[0.30000000000000004,0.7]});
    let settings = normalize_tab_settings(
        &json!({"tab_standard_width":165,"tab_icons":{"enabled":false},"tab_hover_tooltip":true,"tab_active_indicator":false,"tab_style":"floating","panes":{"templates":[{"id":"layout","name":"Layout","root":root}]}}),
    );
    let indicator = serde_json::to_string(&settings.tab_agent_indicator).unwrap();
    let mut config = AppConfig::default();
    apply_tab_settings(&mut config, settings).unwrap();
    assert_eq!(config.tab_standard_width, 165);
    assert!(!config.tab_icons.enabled && config.tab_hover_tooltip && !config.tab_active_indicator);
    assert_eq!(config.tab_style, "floating");
    assert_eq!(
        serde_json::to_string(&config.tab_agent_indicator).unwrap(),
        indicator
    );
    assert_eq!(config.panes.templates[0].root.to_string(), root.to_string());
}

#[test]
fn a_strictly_loaded_config_normalizes_invalid_choices_and_trims_values() {
    let loaded: AppConfig = serde_json::from_value(json!({
        "theme": "default",
        "ui_style": "floating",
        "close_behavior": "close",
        "sftp_start_directory": "root",
        "secret_storage_mode": "hybrid",
        "hidden_renderer_release_secs": 7,
        "favorite_themes": ["nord", "nord", ""],
        "sftp_external_editor": "  code  ",
        "ui_scale_percent": 85
    }))
    .unwrap();

    let config = normalize_loaded_config(&loaded).unwrap();

    assert_eq!(config.ui_scale_percent, 90);
    assert_eq!(config.ui_style, "classic");
    assert_eq!(config.close_behavior, "ask");
    assert_eq!(config.sftp_start_directory, "last");
    assert_eq!(config.secret_storage_mode, "system");
    assert_eq!(
        config.hidden_renderer_release_secs,
        crate::config::limits::DEFAULT_HIDDEN_RENDERER_RELEASE_SECS
    );
    assert_eq!(config.favorite_themes, vec!["nord".to_string()]);
    assert_eq!(config.sftp_external_editor, "code");
}

#[test]
fn a_first_launch_keeps_the_native_layout_and_storage_defaults() {
    let config = normalize_loaded_config(&AppConfig::default()).unwrap();

    assert_eq!(config.theme, "default");
    assert_eq!(config.ui_style, "islands");
    assert_eq!(config.secret_storage_mode, "system");
}

#[test]
fn transfer_direction_preference_and_concurrency_survive_normalization() {
    for (stored, expected) in [
        (None, "balanced"),
        (Some("upload_first"), "upload_first"),
        (Some("download_first"), "download_first"),
        (Some("balanced"), "balanced"),
        (Some("invalid"), "balanced"),
    ] {
        let mut value = json!({"theme": "default", "sftp_max_concurrent_transfers": 4});
        if let Some(stored) = stored {
            value["sftp_transfer_direction_preference"] = json!(stored);
        }
        let loaded: AppConfig = serde_json::from_value(value).unwrap();
        let config = normalize_loaded_config(&loaded).unwrap();
        assert_eq!(config.sftp_transfer_direction_preference, expected);
        assert_eq!(config.sftp_max_concurrent_transfers, 4);
    }
}

#[test]
fn malformed_fields_do_not_discard_valid_siblings() {
    let config = normalize_config(&json!({
        "theme": false, "font_size": 14.5, "scrollback_lines": 7.0, "language": "zh",
        "hidden_shells": ["a", true], "local_shells": [{"id": 1}],
        "future_setting": 1, "tab_icons": {"enabled": false}
    }))
    .unwrap();
    assert_eq!(config.theme, AppConfig::default().theme);
    assert_eq!(config.font_size, AppConfig::default().font_size);
    assert_eq!(config.scrollback_lines, 7);
    assert_eq!(config.language, "zh");
    assert!(config.hidden_shells.is_empty());
    assert!(config.local_shells.is_empty());
    assert!(!config.tab_icons.enabled && config.tab_icons.agents);
}

#[test]
fn an_empty_partial_config_keeps_platform_defaults_except_for_saved_choices() {
    let config = normalize_config(&json!({})).unwrap();
    assert_eq!(
        config.font_family,
        crate::config::terminal_font::detected_font_family()
    );
    assert_eq!(config.font_size, 14);
    assert_eq!(config.scrollback_lines, 10_000);
    assert_eq!(config.sftp_max_concurrent_transfers, 2);
    assert_eq!(config.sftp_transfer_direction_preference, "balanced");
    let expected = AppConfig {
        secret_storage_mode: "system".into(),
        ui_style: "classic".into(),
        update_channel: "stable".into(),
        ..AppConfig::default()
    };
    assert_eq!(
        serde_json::to_value(config).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

#[test]
fn numeric_fields_round_and_clamp_independently() {
    for (key, min, max, sample, rounded) in [
        ("monitor_refresh_interval_secs", 1, 60, 5.6, 6),
        ("terminal_padding_left_px", 0, 80, 6.4, 6),
        ("terminal_log_max_file_size_mb", 1, 1024, 1.5, 2),
        ("terminal_log_retention_days", 0, 3650, 3.6, 4),
        ("terminal_log_max_total_mb", 0, 1_048_576, 2.5, 3),
        ("sftp_transfer_parallelism", 1, 16, 4.5, 5),
        ("sftp_upload_limit_kib", 0, 10_485_760, 2.5, 3),
        ("sftp_download_limit_kib", 0, 10_485_760, 1.0, 1),
        ("reconnect_max_attempts", 1, 99, 2.5, 3),
        ("predictive_echo_threshold_ms", 10, 2000, 30.6, 31),
        ("terminal_letter_spacing", -5, 10, 3.5, 4),
        ("window_blur_radius", 1, 60, 20.6, 21),
        ("window_opacity_percent", 30, 95, 70.4, 70),
        ("notify_command_min_secs", 1, 3600, 10.6, 11),
        ("toast_max_visible", 1, 5, 3.6, 4),
    ] {
        for (input, expected) in [
            (f64::from(min - 1), min),
            (f64::from(max + 1), max),
            (sample, rounded),
        ] {
            let config = normalize_config(&json!({(key): input})).unwrap();
            assert_eq!(
                serde_json::to_value(config).unwrap()[key],
                expected,
                "{key}: {input}"
            );
        }
    }
}

#[test]
fn ui_island_gap_defaults_to_six_and_clamps_to_its_range() {
    let default = normalize_config(&json!({})).unwrap();
    assert_eq!(default.ui_island_gap, 6);

    for (input, expected) in [
        (-12.0, 0),
        (-0.4, 0),
        (0.0, 0),
        (5.6, 6),
        (6.0, 6),
        (10.0, 10),
        (15.5, 16),
        (16.0, 16),
        (40.0, 16),
    ] {
        let config = normalize_config(&json!({"ui_island_gap": input})).unwrap();
        assert_eq!(config.ui_island_gap, expected, "{input}");
    }
}

#[test]
fn window_blur_cells_defaults_to_true_and_keeps_explicit_choices() {
    let default = normalize_config(&json!({})).unwrap();
    assert!(default.window_blur_cells);

    for (input, expected) in [
        (None, true),
        (Some(json!(true)), true),
        (Some(json!(false)), false),
        (Some(json!("false")), true),
        (Some(json!(0)), true),
    ] {
        let mut value = json!({});
        if let Some(input) = input {
            value["window_blur_cells"] = input;
        }
        let config = normalize_config(&value).unwrap();
        assert_eq!(config.window_blur_cells, expected, "{value}");
    }
}

#[test]
fn cursor_blink_defaults_to_true_and_keeps_explicit_choices() {
    let default = normalize_config(&json!({})).unwrap();
    assert!(default.cursor_blink);

    for (input, expected) in [
        (None, true),
        (Some(json!(true)), true),
        (Some(json!(false)), false),
        (Some(json!("false")), true),
        (Some(json!(0)), true),
    ] {
        let mut value = json!({});
        if let Some(input) = input {
            value["cursor_blink"] = input;
        }
        let config = normalize_config(&value).unwrap();
        assert_eq!(config.cursor_blink, expected, "{value}");
    }
}

#[test]
fn cursor_smooth_animation_defaults_to_off_and_cursor_trail_to_false() {
    let default = normalize_config(&json!({})).unwrap();
    assert_eq!(default.cursor_smooth_animation, "off");
    assert!(!default.cursor_trail);

    for (input, expected) in [
        (None, false),
        (Some(json!(true)), true),
        (Some(json!(false)), false),
        (Some(json!("true")), false),
    ] {
        let mut value = json!({});
        if let Some(input) = input {
            value["cursor_trail"] = input;
        }
        let config = normalize_config(&value).unwrap();
        assert_eq!(config.cursor_trail, expected, "{value}");
    }
}

#[test]
fn invalid_types_do_not_coerce_strings_to_numbers_or_booleans() {
    let config = normalize_config(&json!({
        "font_size": "18", "scrollback_lines": -1, "reconnect_max_attempts": "2",
        "hidden_renderer_release_secs": "30", "terminal_log_max_file_size_mb": "5",
        "window_blur": "true", "notify_sound": false, "copy_on_select": true
    }))
    .unwrap();
    assert_eq!(config.font_size, 14);
    assert_eq!(config.scrollback_lines, 10_000);
    assert_eq!(config.reconnect_max_attempts, 5);
    assert_eq!(config.hidden_renderer_release_secs, 10);
    assert_eq!(config.terminal_log_max_file_size_mb, 50);
    assert!(!config.window_blur && !config.notify_sound && config.copy_on_select);
}

#[test]
fn saved_choices_preserve_known_values_and_fall_back_for_unknown_ones() {
    for (key, choices, fallback) in [
        ("secret_storage_mode", &["memory", "password"][..], "system"),
        ("startup_session_restore_mode", &["all"], "active"),
        ("sftp_external_upload", &["auto"], "ask"),
        ("sftp_start_directory", &["home"], "last"),
        ("update_channel", &["beta-dev"], "stable"),
        (
            "update_check_frequency",
            &["weekly", "every-3-days", "never"],
            "daily",
        ),
        ("terminal_log_format", &["raw", "plain"], "both"),
        ("cursor_smooth_animation", &["explicit", "on"], "off"),
        ("predictive_echo", &["always", "off"], "auto"),
        ("window_blur_material", &["mica"], "acrylic"),
        ("ui_style", &["islands"], "classic"),
        ("profile_sort", &["recent"], "default"),
        ("close_behavior", &["tray", "quit"], "ask"),
        ("bell_style", &["visual", "sound"], "none"),
        (
            "notify_sound_name",
            &["chime", "ding", "pop", "rise", "custom"],
            "system",
        ),
    ] {
        for &choice in choices {
            let config = normalize_config(&json!({(key): choice})).unwrap();
            assert_eq!(serde_json::to_value(config).unwrap()[key], choice, "{key}");
        }
        let config = normalize_config(&json!({(key): "unknown"})).unwrap();
        assert_eq!(
            serde_json::to_value(config).unwrap()[key],
            fallback,
            "{key}"
        );
    }
}

#[test]
fn window_blur_material_normalizes_case_and_whitespace() {
    for (stored, expected) in [
        ("Mica", "mica"),
        (" MICA ", "mica"),
        (" Acrylic ", "acrylic"),
        ("unknown", "acrylic"),
    ] {
        let config = normalize_config(&json!({"window_blur_material": stored})).unwrap();
        assert_eq!(config.window_blur_material, expected, "{stored}");
    }
}

#[test]
fn legacy_vault_mode_maps_to_password_storage() {
    let config = normalize_config(&json!({"secret_storage_mode": "vault"})).unwrap();
    assert_eq!(config.secret_storage_mode, "password");
}

#[test]
fn collections_discard_invalid_entries_without_reordering_valid_ones() {
    let config = normalize_config(&json!({
        "favorite_themes": ["b", "b", "", 3, "a"],
        "monitor_visible_metrics": ["load", "load", "invalid", 1],
        "sudo_prompt_patterns": ["a", " ", "", 3, "b"],
        "agent_config_dirs": {"a": "1", "b": "", "c": 1},
        "keymap": {"bindings": {"unknown": ["mod+k"]}},
        "keyword_highlight": {"enabled": false}
    }))
    .unwrap();
    assert_eq!(config.favorite_themes, ["b", "a"]);
    assert_eq!(config.monitor_visible_metrics, ["load"]);
    assert_eq!(config.sudo_prompt_patterns, ["a", "b"]);
    assert_eq!(config.agent_config_dirs.len(), 1);
    assert_eq!(config.agent_config_dirs["a"], "1");
    assert!(config.keymap.bindings.is_empty());
    assert!(!config.keyword_highlight.enabled);
}

#[test]
fn trims_identifiers_but_preserves_spaces_in_paths_and_log_templates() {
    let config = normalize_config(&json!({
        "default_proxy_id": "  p1  ", "terminal_shell_custom_path": "  nu  ",
        "zmodem_download_directory": " /tmp ", "terminal_log_name_template": " a "
    }))
    .unwrap();
    assert_eq!(config.default_proxy_id, "p1");
    assert_eq!(config.terminal_shell_custom_path, "  nu  ");
    assert_eq!(config.zmodem_download_directory, " /tmp ");
    assert_eq!(config.terminal_log_name_template, " a ");
    let blank = normalize_config(&json!({"terminal_log_name_template": "  "})).unwrap();
    assert_eq!(
        blank.terminal_log_name_template,
        AppConfig::default().terminal_log_name_template
    );
}
