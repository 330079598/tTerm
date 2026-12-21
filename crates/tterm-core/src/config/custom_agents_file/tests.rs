use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::*;

fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!("config-{}.json", uuid::Uuid::new_v4()))
}

fn agent(id: &str, name: &str) -> CustomAgent {
    CustomAgent {
        id: id.to_string(),
        display_name: name.to_string(),
        icon: String::new(),
        color: String::new(),
        executables: vec![id.to_string()],
        packages: Vec::new(),
        headless_subcommands: Vec::new(),
        headless_flags: Vec::new(),
        value_options: Vec::new(),
        reports_stops: false,
        prefer_report_cwd: false,
        resume_argv: Vec::new(),
        integration: None,
    }
}

fn agents() -> BTreeMap<String, CustomAgent> {
    BTreeMap::from([("my-agent".to_string(), agent("my-agent", "My Agent"))])
}

#[test]
fn saving_custom_agents_writes_and_normalizes_them() {
    let path = temp_path();
    let mut incoming = agents();
    incoming.get_mut("my-agent").unwrap().color = " #AABBCC ".to_string();
    incoming.get_mut("my-agent").unwrap().display_name = "  My Agent  ".to_string();

    let saved = save_custom_agents_in(&path, incoming).expect("save agents");

    assert_eq!(saved.custom_agents["my-agent"].display_name, "My Agent");
    assert_eq!(saved.custom_agents["my-agent"].color, "#aabbcc");
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.custom_agents, saved.custom_agents);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn saving_custom_agents_keeps_unknown_keys_byte_for_byte() {
    let path = temp_path();
    let content = serde_json::to_string_pretty(&AppConfig {
        font_size: 23,
        ..AppConfig::default()
    })
    .expect("seed config");
    let raw = r#"[123456789012345678901234567890,1.2300e+05]"#;
    let extended = content.replacen('{', &format!(r#"{{"future":{raw},"#), 1);
    fs::write(&path, extended).expect("seed config");

    let saved = save_custom_agents_in(&path, agents()).expect("save agents");

    let on_disk = fs::read_to_string(&path).expect("read config");
    let fields: Fields = serde_json::from_str(&on_disk).expect("parse fields");
    assert_eq!(fields["future"].get(), raw);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.font_size, 23);
    assert_eq!(reloaded.custom_agents, saved.custom_agents);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_missing_config_gets_a_complete_first_file() {
    let path = temp_path();

    let saved = save_custom_agents_in(&path, agents()).expect("first save");

    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.theme, AppConfig::default().theme);
    assert_eq!(reloaded.custom_agents, saved.custom_agents);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn invalid_custom_agents_are_refused_without_touching_the_file() {
    let path = temp_path();
    let seed = serde_json::to_string_pretty(&AppConfig::default()).expect("seed");
    fs::write(&path, &seed).expect("seed config");

    let mut mismatch = agents();
    mismatch.insert("other".to_string(), agent("my-agent", "My Agent"));
    assert!(save_custom_agents_in(&path, mismatch).is_err());

    let mut reserved = agents();
    reserved.clear();
    reserved.insert("claude".to_string(), agent("claude", "Claude"));
    let error = save_custom_agents_in(&path, reserved).expect_err("reserved id");
    assert!(error.contains("reserved"), "{error}");

    let mut too_many = BTreeMap::new();
    for index in 0..=64 {
        let id = format!("agent-{index}");
        too_many.insert(id.clone(), agent(&id, "Agent"));
    }
    assert!(save_custom_agents_in(&path, too_many).is_err());
    assert_eq!(fs::read_to_string(&path).expect("read config"), seed);
    fs::remove_file(path).expect("remove config");
}

#[test]
fn an_unreadable_config_is_not_overwritten_with_defaults() {
    let path = temp_path();
    for damaged in ["{", "[]", "null", r#"{"theme":false}"#] {
        fs::write(&path, damaged).expect("damaged config");
        assert!(save_custom_agents_in(&path, agents()).is_err());
        assert_eq!(fs::read_to_string(&path).expect("read config"), damaged);
    }
    fs::remove_file(path).expect("remove config");
}

#[test]
fn malformed_entries_in_an_existing_file_are_dropped_on_normalize() {
    let path = temp_path();
    let config = json!({
        "theme": "default",
        "custom_agents": {
            "my-agent": {
                "id": "my-agent",
                "displayName": "My Agent",
                "executables": ["my-agent"]
            },
            "broken": {"id": "broken", "displayName": ""}
        }
    });
    let content = serde_json::to_string_pretty(&config).expect("seed");
    fs::write(&path, content).expect("seed config");
    let loaded = crate::config::load_config_at(&path).expect("load config");
    let normalized = crate::config::app_config_normalize::normalize_loaded_config(&loaded)
        .expect("normalize config");
    assert_eq!(
        normalized.custom_agents.keys().collect::<Vec<_>>(),
        ["my-agent"]
    );

    let saved = save_custom_agents_in(&path, agents()).expect("save agents");
    assert!(saved.custom_agents.contains_key("my-agent"));
    fs::remove_file(path).expect("remove config");
}

#[test]
fn a_future_integration_kind_does_not_block_saving_custom_agents() {
    let path = temp_path();
    let config = json!({
        "theme": "default",
        "custom_agents": {
            "future-agent": {
                "id": "future-agent",
                "displayName": "Future Agent",
                "integration": {"kind": "futureIntegration", "option": true}
            }
        }
    });
    fs::write(&path, serde_json::to_string_pretty(&config).expect("seed")).expect("seed config");

    let saved = save_custom_agents_in(&path, agents()).expect("save agents");
    assert_eq!(saved.custom_agents.keys().collect::<Vec<_>>(), ["my-agent"]);
    let reloaded = crate::config::load_config_at(&path).expect("reload config");
    assert_eq!(reloaded.custom_agents, saved.custom_agents);
    fs::remove_file(path).expect("remove config");
}
