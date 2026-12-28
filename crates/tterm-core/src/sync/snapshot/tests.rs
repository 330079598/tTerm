use std::collections::BTreeMap;

use serde_json::json;

use super::SETTINGS;
use super::SYNCED_SETTINGS;
use super::normalize;
use crate::agents::custom::CustomAgent;
use crate::config::AppConfig;
use crate::sync::merge::Collection;
use crate::sync::merge::SyncRecord;
use crate::sync::merge::merge_collection;

fn custom_agent(id: &str, name: &str) -> serde_json::Value {
    json!({
        "id": id,
        "displayName": name,
        "executables": [id],
        "resumeArgv": [id, "--resume", "{session}"]
    })
}

#[test]
fn every_synced_setting_names_a_config_field() {
    let config = serde_json::to_value(AppConfig::default()).unwrap();
    for key in SYNCED_SETTINGS {
        assert!(config.get(key).is_some(), "{key} is not a config field");
    }
    assert!(SYNCED_SETTINGS.contains(&"ui_island_gap"));
    assert!(SYNCED_SETTINGS.contains(&"window_blur_cells"));
    assert!(SYNCED_SETTINGS.contains(&"tab_icons"));
    assert!(SYNCED_SETTINGS.contains(&"tab_agent_indicator"));
    assert!(SYNCED_SETTINGS.contains(&"tray_agent_animation"));
    assert!(SYNCED_SETTINGS.contains(&"custom_agents"));
    assert!(SYNCED_SETTINGS.contains(&"cursor_blink"));
    assert!(SYNCED_SETTINGS.contains(&"cursor_smooth_animation"));
    assert!(SYNCED_SETTINGS.contains(&"cursor_trail"));
}

#[test]
fn custom_agents_collect_normalize_and_apply_round_trip() {
    let mut config = AppConfig::default();
    let agent: CustomAgent =
        serde_json::from_value(custom_agent("my-agent", "My Agent")).expect("valid agent");
    config.custom_agents.insert("my-agent".to_string(), agent);
    let collected = serde_json::to_value(&config).unwrap()["custom_agents"].clone();
    let collection = Collection::from([(
        "custom_agents".to_string(),
        SyncRecord::new(collected, None),
    )]);

    let normalized = normalize(SETTINGS, &collection).expect("normalize settings");

    let mut fields = serde_json::to_value(AppConfig::default()).unwrap();
    fields["custom_agents"] = normalized["custom_agents"].data.clone();
    let applied: AppConfig = serde_json::from_value(fields).expect("apply settings");
    assert_eq!(applied.custom_agents, config.custom_agents);
}

#[test]
fn corrupt_remote_custom_agents_normalize_to_an_empty_map() {
    let collection = Collection::from([(
        "custom_agents".to_string(),
        SyncRecord::new(
            json!({
                "bad": {"id": "bad id", "displayName": ""},
                "mismatch": {"id": "other", "displayName": "Other"},
                "claude": {"id": "claude", "displayName": "Claude"}
            }),
            None,
        ),
    )]);

    let normalized = normalize(SETTINGS, &collection).expect("normalize settings");

    assert_eq!(normalized["custom_agents"].data, json!({}));
}

#[test]
fn concurrent_custom_agent_additions_merge_both_devices() {
    let base = Collection::from([(
        "custom_agents".to_string(),
        SyncRecord::new(json!({}), None),
    )]);
    let local = Collection::from([(
        "custom_agents".to_string(),
        SyncRecord::new(
            json!({"agent-a": custom_agent("agent-a", "Agent A")}),
            Some(1),
        ),
    )]);
    let remote = Collection::from([(
        "custom_agents".to_string(),
        SyncRecord::new(
            json!({"agent-b": custom_agent("agent-b", "Agent B")}),
            Some(2),
        ),
    )]);

    let outcome = merge_collection(Some(&base), &local, &remote);
    assert_eq!(outcome.conflicts, ["custom_agents"]);
    let normalized = normalize(SETTINGS, &outcome.merged).expect("normalize merged");
    let agents: BTreeMap<String, CustomAgent> =
        serde_json::from_value(normalized["custom_agents"].data.clone()).expect("agents");
    assert_eq!(
        agents.keys().map(String::as_str).collect::<Vec<_>>(),
        ["agent-a", "agent-b"]
    );
}
