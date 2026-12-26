use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;

use super::*;
use crate::config::tab_agent_indicator::TabAgentIndicatorConfig;
use crate::config::tab_icons::{TabIconConfig, TabIconStyle};
use crate::config::titlebar_buttons::{TitleBarButtonEntry, TitleBarButtonId, TitleBarButtonZone};

fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
}

fn seeded(config: &AppConfig) -> (PathBuf, String) {
    let path = temp_path();
    let content = serde_json::to_string_pretty(config).expect("config serializes");
    fs::write(&path, &content).expect("seed config");
    (path, content)
}

fn all_fields() -> TabAppearanceEdit {
    TabAppearanceEdit {
        tab_width_mode: Some("standard".to_string()),
        tab_standard_width: Some(180),
        tab_hover_tooltip: Some(true),
        tab_icons_enabled: Some(false),
        ..TabAppearanceEdit::default()
    }
}

/// A saved look with both of its choices set.
fn style(icon: &str, color: &str) -> TabIconStyle {
    TabIconStyle {
        icon: Some(icon.to_string()),
        color: Some(color.to_string()),
    }
}

/// The shell choices an edit sets, keyed by the spelling the edit passes.
fn shell_choices(
    entries: &[(&str, Option<TabIconStyle>)],
) -> BTreeMap<String, Option<TabIconStyle>> {
    entries
        .iter()
        .map(|(key, style)| ((*key).to_string(), style.clone()))
        .collect()
}

/// The raw JSON the file has for each saved shell look, by shell key.
fn raw_shells(path: &Path) -> IndexMap<String, String> {
    let fields: Fields =
        serde_json::from_str(&fs::read_to_string(path).expect("read config")).expect("fields");
    let icons: TabIconFields =
        serde_json::from_str(fields["tab_icons"].get()).expect("parse tab icons");
    let shells: IndexMap<String, Box<serde_json::value::RawValue>> =
        serde_json::from_str(icons["shells"].get()).expect("parse shells");
    shells
        .into_iter()
        .map(|(key, raw)| (key, raw.get().to_string()))
        .collect()
}

/// The raw JSON the file has inside its `tab_icons` object.
fn raw_icons(path: &Path) -> TabIconFields {
    let fields: Fields =
        serde_json::from_str(&fs::read_to_string(path).expect("read config")).expect("fields");
    serde_json::from_str(fields["tab_icons"].get()).expect("parse tab icons")
}

/// The raw JSON the file has inside its `tab_agent_indicator` object.
fn raw_indicator(path: &Path) -> AgentIndicatorFields {
    let fields: Fields =
        serde_json::from_str(&fs::read_to_string(path).expect("read config")).expect("fields");
    serde_json::from_str(fields["tab_agent_indicator"].get()).expect("parse tab agent indicator")
}

#[test]
fn a_missing_config_gets_a_complete_first_file() {
    let path = temp_path();

    save_at(&path, &all_fields()).expect("first save");

    let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
        .expect("parse config fields");
    assert_eq!(fields["tab_width_mode"].get(), r#""standard""#);
    assert_eq!(fields["tab_standard_width"].get(), "180");
    assert_eq!(fields["tab_hover_tooltip"].get(), "true");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_width_mode, "standard");
    assert_eq!(reloaded.tab_standard_width, 180);
    assert!(reloaded.tab_hover_tooltip);
    assert!(!reloaded.tab_icons.enabled);
    assert_eq!(reloaded.theme, AppConfig::default().theme);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_first_config_gets_the_agent_logo_shell_and_indicator_choices() {
    let path = temp_path();
    let edit = TabAppearanceEdit {
        tab_icons_agents: Some(false),
        tab_icons_shells: Some(shell_choices(&[("Fish", Some(style("fish", "#4CAF7A")))])),
        tab_agent_indicator: Some(TabAgentIndicatorConfig {
            working: "crab".to_string(),
            waiting: "still".to_string(),
            working_color: "#123456".to_string(),
            waiting_color: String::new(),
        }),
        ..TabAppearanceEdit::default()
    };

    save_at(&path, &edit).expect("first save");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(!reloaded.tab_icons.agents);
    assert_eq!(
        reloaded.tab_icons.shells["fish"].icon.as_deref(),
        Some("fish")
    );
    assert_eq!(
        reloaded.tab_icons.shells["fish"].color.as_deref(),
        Some("#4caf7a")
    );
    assert_eq!(reloaded.tab_agent_indicator.working, "crab");
    assert_eq!(reloaded.tab_agent_indicator.waiting, "still");
    assert_eq!(reloaded.tab_agent_indicator.working_color, "#123456");
    assert_eq!(reloaded.tab_agent_indicator.waiting_color, "");
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_in_a_config_directory_writes_its_config_file() {
    let dir = std::env::temp_dir().join(format!("config-{}", uuid::Uuid::new_v4()));

    save_tab_appearance_in(&dir, &all_fields()).expect("save in directory");

    let reloaded = crate::config::load_config_at(&dir.join("config.json")).expect("reload config");
    assert_eq!(reloaded.tab_width_mode, "standard");
    assert_eq!(reloaded.tab_standard_width, 180);
    assert!(!reloaded.tab_icons.enabled);
    fs::remove_dir_all(dir).expect("remove config directory");
}

#[test]
fn saving_the_hover_tooltip_round_trips_and_keeps_unknown_keys() {
    let (path, content) = seeded(&AppConfig {
        font_size: 23,
        tab_hover_tooltip: false,
        ..AppConfig::default()
    });
    let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
    let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
    fs::write(&path, &extended).expect("extend config");

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_hover_tooltip: Some(true),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save hover tooltip");

    let saved = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
    assert_eq!(fields["tab_hover_tooltip"].get(), "true");
    assert_eq!(fields["future"].get(), raw);
    assert_eq!(fields["font_size"].get(), "23");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(reloaded.tab_hover_tooltip);
    assert_eq!(reloaded.font_size, 23);

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_hover_tooltip: Some(false),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save the hidden hover tooltip");

    let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
        .expect("parse config fields");
    assert_eq!(fields["tab_hover_tooltip"].get(), "false");
    assert_eq!(fields["future"].get(), raw);
    assert!(
        !crate::config::load_config_at(&path)
            .expect("reload config")
            .tab_hover_tooltip
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_the_active_indicator_round_trips_and_keeps_unknown_keys() {
    let (path, content) = seeded(&AppConfig {
        font_size: 23,
        tab_active_indicator: true,
        ..AppConfig::default()
    });
    let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
    let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
    fs::write(&path, &extended).expect("extend config");

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_active_indicator: Some(false),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save hidden active indicator");

    let saved = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
    assert_eq!(fields["tab_active_indicator"].get(), "false");
    assert_eq!(fields["future"].get(), raw);
    assert_eq!(fields["font_size"].get(), "23");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(!reloaded.tab_active_indicator);
    assert_eq!(reloaded.font_size, 23);

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_active_indicator: Some(true),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save shown active indicator");

    let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
        .expect("parse config fields");
    assert_eq!(fields["tab_active_indicator"].get(), "true");
    assert_eq!(fields["future"].get(), raw);
    assert!(
        crate::config::load_config_at(&path)
            .expect("reload config")
            .tab_active_indicator
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_keeps_unrelated_unknown_and_nested_settings() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("python", "#123456"));
    shells.insert("git bash".to_string(), style("git", ""));
    let (path, content) = seeded(&AppConfig {
        font_size: 23,
        tab_icons: TabIconConfig {
            enabled: true,
            agents: true,
            shells,
        },
        ..AppConfig::default()
    });
    let raw = r#"{"precision":123456789012345678901234567890,"exponent":1.2300e+45}"#;
    let seeded_fields: Fields = serde_json::from_str(&content).expect("parse seeded fields");
    let seeded_icons: TabIconFields =
        serde_json::from_str(seeded_fields["tab_icons"].get()).expect("parse seeded tab icons");
    let shells = seeded_icons["shells"].get().to_owned();
    let extended = content
        .replacen('{', &format!(r#"{{"future":{raw},"#), 1)
        .replacen(
            "\"tab_icons\": {",
            "\"tab_icons\": {\"future\":1.2300e+05,",
            1,
        );
    fs::write(&path, &extended).expect("extend config");

    save_at(&path, &all_fields()).expect("tab appearance save");

    let saved = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&saved).expect("parse config fields");
    assert_eq!(fields["future"].get(), raw);
    let icons: TabIconFields =
        serde_json::from_str(fields["tab_icons"].get()).expect("parse tab icons");
    assert_eq!(icons["shells"].get(), shells);
    assert_eq!(icons["future"].get(), "1.2300e+05");
    assert_eq!(icons["enabled"].get(), "false");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_width_mode, "standard");
    assert_eq!(reloaded.tab_standard_width, 180);
    assert!(reloaded.tab_hover_tooltip);
    assert!(!reloaded.tab_icons.enabled);
    assert!(reloaded.tab_icons.agents);
    assert_eq!(reloaded.font_size, 23);
    assert_eq!(reloaded.tab_icons.shells.len(), 2);
    assert_eq!(
        reloaded.tab_icons.shells["pwsh"].icon.as_deref(),
        Some("python")
    );
    assert_eq!(
        reloaded.tab_icons.shells["pwsh"].color.as_deref(),
        Some("#123456")
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_the_agent_logo_keeps_the_rest_of_the_tab_icons() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    let (path, content) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            enabled: false,
            agents: true,
            shells,
        },
        ..AppConfig::default()
    });
    let extended = content.replacen("\"tab_icons\": {", "\"tab_icons\": {\"future\":[1,2],", 1);
    fs::write(&path, &extended).expect("extend config");
    let untouched = raw_shells(&path)["pwsh"].clone();

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_agents: Some(false),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save agent logo choice");

    let icons = raw_icons(&path);
    assert_eq!(icons["future"].get(), "[1,2]");
    assert_eq!(icons["enabled"].get(), "false");
    assert_eq!(icons["agents"].get(), "false");
    assert_eq!(raw_shells(&path)["pwsh"], untouched);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(!reloaded.tab_icons.enabled);
    assert!(!reloaded.tab_icons.agents);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_a_shell_keeps_the_other_shells_and_unknown_keys() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    shells.insert(
        "fish".to_string(),
        TabIconStyle {
            icon: Some("fish".to_string()),
            color: None,
        },
    );
    let (path, content) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            enabled: true,
            agents: true,
            shells,
        },
        ..AppConfig::default()
    });
    let extended = content.replacen(
        "\"tab_icons\": {",
        "\"tab_icons\": {\"future\":1.2300e+05,",
        1,
    );
    fs::write(&path, &extended).expect("extend config");
    let untouched = raw_shells(&path)["pwsh"].clone();

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_shells: Some(shell_choices(&[
                ("  Git Bash ", Some(style("logo:git", "#ABCDEF"))),
                ("fish", None),
            ])),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save shell choices");

    let saved = raw_shells(&path);
    assert_eq!(saved["pwsh"], untouched);
    assert_eq!(
        saved["git bash"],
        r##"{"icon":"logo:git","color":"#abcdef"}"##
    );
    assert!(!saved.contains_key("fish"), "{saved:?}");
    assert_eq!(raw_icons(&path)["future"].get(), "1.2300e+05");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(
        reloaded.tab_icons.shells["pwsh"].icon.as_deref(),
        Some("logo:powershell")
    );
    assert_eq!(
        reloaded.tab_icons.shells["git bash"].icon.as_deref(),
        Some("logo:git")
    );
    assert_eq!(
        reloaded.tab_icons.shells["git bash"].color.as_deref(),
        Some("#abcdef")
    );
    assert!(!reloaded.tab_icons.shells.contains_key("fish"));
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_a_shell_keeps_the_keys_beside_its_icon() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    let (path, content) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            shells,
            ..TabIconConfig::default()
        },
        ..AppConfig::default()
    });
    let extended = content.replacen(
        r#""icon": "logo:powershell""#,
        r#""future": 1, "icon": "logo:powershell""#,
        1,
    );
    fs::write(&path, &extended).expect("extend config");

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_shells: Some(shell_choices(&[("pwsh", Some(style("server", "#ABCDEF")))])),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save shell look");

    assert_eq!(
        raw_shells(&path)["pwsh"],
        r##"{"future":1,"icon":"server","color":"#abcdef"}"##
    );
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(
        reloaded.tab_icons.shells["pwsh"].icon.as_deref(),
        Some("server")
    );
    assert_eq!(
        reloaded.tab_icons.shells["pwsh"].color.as_deref(),
        Some("#abcdef")
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_shell_saved_under_another_spelling_is_replaced() {
    let mut shells = BTreeMap::new();
    shells.insert("Git Bash".to_string(), style("logo:git", "#f03c2e"));
    let (path, _) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            shells,
            ..TabIconConfig::default()
        },
        ..AppConfig::default()
    });

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_shells: Some(shell_choices(&[("  GIT BASH ", Some(style("code", "")))])),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save shell choice");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    let keys: Vec<&String> = reloaded.tab_icons.shells.keys().collect();
    assert_eq!(keys, ["git bash"]);
    assert_eq!(
        reloaded.tab_icons.shells["git bash"].icon.as_deref(),
        Some("code")
    );
    assert_eq!(
        reloaded.tab_icons.shells["git bash"].color.as_deref(),
        Some("")
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_shell_whose_look_is_invalid_forgets_the_shell() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    let (path, _) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            shells,
            ..TabIconConfig::default()
        },
        ..AppConfig::default()
    });
    let invalid = TabIconStyle {
        icon: Some("not-an-icon".to_string()),
        color: Some("red".to_string()),
    };

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_shells: Some(shell_choices(&[("pwsh", Some(invalid))])),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save invalid look");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert!(reloaded.tab_icons.shells.is_empty());
    assert_eq!(raw_shells(&path).len(), 0);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_empty_shell_map_leaves_the_saved_shells_alone() {
    let mut shells = BTreeMap::new();
    shells.insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    let (path, _) = seeded(&AppConfig {
        tab_icons: TabIconConfig {
            shells,
            ..TabIconConfig::default()
        },
        ..AppConfig::default()
    });
    let untouched = raw_shells(&path)["pwsh"].clone();

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_icons_shells: Some(BTreeMap::new()),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save an empty shell map");

    assert_eq!(raw_shells(&path)["pwsh"], untouched);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_keeps_the_unknown_keys_beside_the_indicator() {
    let (path, content) = seeded(&AppConfig::default());
    let extended = content.replacen(
        "\"tab_agent_indicator\": {",
        "\"tab_agent_indicator\": {\"future\":{\"working\":\"bogus\"},",
        1,
    );
    fs::write(&path, &extended).expect("extend config");

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_agent_indicator: Some(TabAgentIndicatorConfig {
                working: "disc".to_string(),
                waiting: "crab".to_string(),
                working_color: "#ABCDEF".to_string(),
                waiting_color: String::new(),
            }),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save indicator settings");

    let saved = raw_indicator(&path);
    assert_eq!(saved["future"].get(), r#"{"working":"bogus"}"#);
    assert_eq!(saved["working"].get(), r#""disc""#);
    assert_eq!(saved["waiting"].get(), r#""crab""#);
    assert_eq!(saved["working_color"].get(), "\"#abcdef\"");
    assert_eq!(saved["waiting_color"].get(), "\"\"");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_agent_indicator.working, "disc");
    assert_eq!(reloaded.tab_agent_indicator.waiting, "crab");
    assert_eq!(reloaded.tab_agent_indicator.working_color, "#abcdef");
    assert_eq!(reloaded.tab_agent_indicator.waiting_color, "");
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unknown_indicator_style_and_a_bad_color_fall_back_to_the_defaults() {
    let (path, _) = seeded(&AppConfig {
        tab_agent_indicator: TabAgentIndicatorConfig {
            working: "comet".to_string(),
            waiting: "still".to_string(),
            working_color: "#123456".to_string(),
            waiting_color: "#654321".to_string(),
        },
        ..AppConfig::default()
    });

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_agent_indicator: Some(TabAgentIndicatorConfig {
                working: "sideways".to_string(),
                waiting: "blink".to_string(),
                working_color: "red".to_string(),
                waiting_color: "#12345".to_string(),
            }),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save invalid indicator settings");

    let defaults = crate::config::tab_agent_indicator::TabAgentIndicatorConfig::default();
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_agent_indicator.working, defaults.working);
    assert_eq!(reloaded.tab_agent_indicator.waiting, defaults.waiting);
    assert_eq!(reloaded.tab_agent_indicator.working_color, "");
    assert_eq!(reloaded.tab_agent_indicator.waiting_color, "");
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_edit_sets_the_agent_logos_and_the_shell_choices() {
    let mut config = AppConfig::default();
    config
        .tab_icons
        .shells
        .insert("zsh".to_string(), style("logo:zsh", "#f15a24"));
    config
        .tab_icons
        .shells
        .insert("PWSh".to_string(), style("logo:powershell", "#3b9ae1"));
    let edit = TabAppearanceEdit {
        tab_icons_agents: Some(false),
        tab_icons_shells: Some(shell_choices(&[
            ("  Git Bash ", Some(style("logo:git", "#ABCDEF"))),
            ("zsh", Some(style("not-an-icon", "red"))),
            (" pwsh ", Some(style("square-chevron-right", "#3B9AE1"))),
            ("   ", Some(style("logo:git", ""))),
        ])),
        ..TabAppearanceEdit::default()
    };

    edit.apply_to_config(&mut config).expect("edit applies");

    assert!(!config.tab_icons.agents);
    assert!(config.tab_icons.enabled);
    assert_eq!(
        config.tab_icons.shells.keys().collect::<Vec<_>>(),
        ["git bash", "pwsh"]
    );
    let git_bash = config
        .tab_icons
        .shells
        .get("git bash")
        .expect("git bash saved");
    assert_eq!(git_bash.icon.as_deref(), Some("logo:git"));
    assert_eq!(git_bash.color.as_deref(), Some("#abcdef"));
    let pwsh = config.tab_icons.shells.get("pwsh").expect("pwsh saved");
    assert_eq!(pwsh.icon.as_deref(), Some("square-chevron-right"));
    assert_eq!(pwsh.color.as_deref(), Some("#3b9ae1"));
}

#[test]
fn a_saved_edit_reads_back_as_the_config_it_applies_to() {
    let (path, _) = seeded(&AppConfig::default());
    let edit = TabAppearanceEdit {
        tab_width_mode: Some("adaptive".to_string()),
        tab_standard_width: Some(200),
        tab_hover_tooltip: Some(true),
        tab_active_indicator: Some(false),
        tab_style: Some("floating".to_string()),
        tab_icons_enabled: Some(true),
        tab_icons_agents: Some(false),
        tab_icons_shells: Some(shell_choices(&[
            ("fish", Some(style("logo:nushell", "#4E9A06"))),
            ("pwsh", None),
        ])),
        tab_agent_indicator: Some(TabAgentIndicatorConfig {
            working: "braille".to_string(),
            waiting: "still".to_string(),
            working_color: "#123456".to_string(),
            waiting_color: "#ABCDEF".to_string(),
        }),
        titlebar_buttons: None,
    };
    let mut expected = AppConfig::default();
    expected
        .tab_icons
        .shells
        .insert("pwsh".to_string(), style("logo:powershell", "#3b9ae1"));
    edit.apply_to_config(&mut expected).expect("edit applies");

    save_at(&path, &edit).expect("save every field");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_width_mode, expected.tab_width_mode);
    assert_eq!(reloaded.tab_standard_width, expected.tab_standard_width);
    assert_eq!(reloaded.tab_hover_tooltip, expected.tab_hover_tooltip);
    assert_eq!(reloaded.tab_active_indicator, expected.tab_active_indicator);
    assert_eq!(reloaded.tab_style, expected.tab_style);
    assert_eq!(reloaded.tab_icons.enabled, expected.tab_icons.enabled);
    assert_eq!(reloaded.tab_icons.agents, expected.tab_icons.agents);
    assert_eq!(reloaded.tab_icons.shells, expected.tab_icons.shells);
    assert_eq!(reloaded.tab_agent_indicator, expected.tab_agent_indicator);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unknown_width_mode_is_refused_without_touching_the_file() {
    let (path, content) = seeded(&AppConfig::default());

    let error = save_at(
        &path,
        &TabAppearanceEdit {
            tab_width_mode: Some("wide".to_string()),
            tab_standard_width: Some(200),
            tab_icons_enabled: Some(false),
            ..TabAppearanceEdit::default()
        },
    )
    .expect_err("an unknown width mode is refused");

    assert!(error.contains("wide"), "{error}");
    assert!(error.contains("'adaptive' or 'standard'"), "{error}");
    assert_eq!(fs::read_to_string(&path).expect("read config"), content);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_width_mode_is_stored_with_the_case_and_spacing_of_its_choice() {
    let (path, _) = seeded(&AppConfig::default());

    save_at(
        &path,
        &TabAppearanceEdit {
            tab_width_mode: Some("  Standard ".to_string()),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("mixed-case width mode");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.tab_width_mode, "standard");
    assert_eq!(
        reloaded.tab_standard_width,
        AppConfig::default().tab_standard_width
    );
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_standard_width_outside_the_accepted_range_is_clamped() {
    let cases = [
        (0, 80),
        (20, 80),
        (79, 80),
        (80, 80),
        (300, 300),
        (301, 300),
    ];

    for (requested, expected) in cases {
        let mut config = AppConfig::default();
        TabAppearanceEdit {
            tab_standard_width: Some(requested),
            ..TabAppearanceEdit::default()
        }
        .apply_to_config(&mut config)
        .expect("width applies");
        assert_eq!(config.tab_standard_width, expected, "width {requested}");

        let (path, _) = seeded(&AppConfig::default());
        save_at(
            &path,
            &TabAppearanceEdit {
                tab_standard_width: Some(requested),
                ..TabAppearanceEdit::default()
            },
        )
        .expect("width save");
        let reloaded = crate::config::load_config_at(&path).expect("reload config");
        assert_eq!(reloaded.tab_standard_width, expected, "width {requested}");
        fs::remove_file(path).expect("remove config");
    }

    assert_eq!(clamp_tab_standard_width(u16::MAX), 300);
}

#[test]
fn an_unreadable_config_is_not_overwritten_with_defaults() {
    let path = temp_path();
    for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
        fs::write(&path, damaged).expect("damaged config");
        assert!(save_at(&path, &all_fields()).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
    }
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_config_whose_tab_icons_is_not_an_object_is_not_overwritten() {
    let (path, content) = seeded(&AppConfig::default());
    let damaged = content.replacen('{', r#"{"tab_icons":[],"#, 1);
    fs::write(&path, &damaged).expect("damaged tab icons");

    assert!(save_at(&path, &all_fields()).is_err());

    assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_edit_that_sets_no_field_leaves_the_config_alone() {
    let mut config = AppConfig {
        font_size: 19,
        ..AppConfig::default()
    };
    let before = serde_json::to_value(&config).expect("serialize config");

    TabAppearanceEdit::default()
        .apply_to_config(&mut config)
        .expect("empty edit");

    assert_eq!(
        serde_json::to_value(&config).expect("serialize config"),
        before
    );
}

#[test]
fn a_refused_width_mode_applies_no_other_field() {
    let mut config = AppConfig::default();
    let before = serde_json::to_value(&config).expect("serialize config");

    assert!(
        TabAppearanceEdit {
            tab_width_mode: Some("fixed".to_string()),
            tab_standard_width: Some(200),
            tab_hover_tooltip: Some(true),
            tab_active_indicator: Some(false),
            tab_style: Some("floating".to_string()),
            tab_icons_enabled: Some(false),
            tab_icons_agents: Some(false),
            tab_icons_shells: Some(shell_choices(&[("fish", Some(style("fish", "")))])),
            tab_agent_indicator: Some(TabAgentIndicatorConfig {
                working: "crab".to_string(),
                ..TabAgentIndicatorConfig::default()
            }),
            titlebar_buttons: None,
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
fn saving_titlebar_buttons_normalizes_them_and_preserves_other_fields() {
    let (path, _) = seeded(&AppConfig {
        font_size: 23,
        ..AppConfig::default()
    });
    let buttons = vec![
        TitleBarButtonEntry {
            id: " Tunnels ".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: false,
        },
        TitleBarButtonEntry {
            id: "tunnels".to_string(),
            zone: TitleBarButtonZone::AfterTabs,
            visible: true,
        },
        TitleBarButtonEntry {
            id: "future_button".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: true,
        },
        TitleBarButtonEntry {
            id: "settings".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: false,
        },
    ];

    save_at(
        &path,
        &TabAppearanceEdit {
            titlebar_buttons: Some(buttons.clone()),
            ..TabAppearanceEdit::default()
        },
    )
    .expect("save titlebar buttons");

    let fields: Fields = serde_json::from_str(&fs::read_to_string(&path).expect("read config"))
        .expect("parse config fields");
    assert_eq!(fields["font_size"].get(), "23");
    let raw: Vec<TitleBarButtonEntry> =
        serde_json::from_str(fields["titlebar_buttons"].get()).expect("parse buttons");
    assert_eq!(raw.len(), TitleBarButtonId::ALL.len());
    assert_eq!(raw[0].id, "tunnels");
    assert_eq!(raw[0].zone, TitleBarButtonZone::Right);
    assert!(!raw[0].visible);
    assert_eq!(raw.iter().filter(|entry| entry.id == "tunnels").count(), 1);
    assert!(!raw.iter().any(|entry| entry.id == "future_button"));
    let settings = raw
        .iter()
        .find(|entry| entry.id == "settings")
        .expect("settings included");
    assert!(settings.visible);

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.font_size, 23);
    assert_eq!(reloaded.titlebar_buttons, raw);
    let mut expected = AppConfig::default();
    TabAppearanceEdit {
        titlebar_buttons: Some(buttons),
        ..TabAppearanceEdit::default()
    }
    .apply_to_config(&mut expected)
    .expect("edit applies");
    assert_eq!(reloaded.titlebar_buttons, expected.titlebar_buttons);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_first_config_gets_normalized_titlebar_buttons() {
    let path = temp_path();
    let edit = TabAppearanceEdit {
        titlebar_buttons: Some(vec![TitleBarButtonEntry {
            id: "settings".to_string(),
            zone: TitleBarButtonZone::Right,
            visible: false,
        }]),
        ..TabAppearanceEdit::default()
    };

    save_at(&path, &edit).expect("first save");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.titlebar_buttons.len(), TitleBarButtonId::ALL.len());
    let settings = reloaded
        .titlebar_buttons
        .iter()
        .find(|entry| entry.id == "settings")
        .expect("settings included");
    assert!(settings.visible);
    assert_eq!(reloaded.theme, AppConfig::default().theme);
    fs::remove_file(path).expect("remove config");
}
