use std::collections::BTreeMap;

use serde_json::json;

use super::*;

fn minimal_agent(id: &str) -> CustomAgent {
    CustomAgent {
        id: id.to_string(),
        display_name: "My Agent".to_string(),
        icon: String::new(),
        color: String::new(),
        executables: Vec::new(),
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

fn json_hooks_agent() -> CustomAgent {
    let mut agent = minimal_agent("my-agent");
    agent.executables = vec!["my-agent".to_string()];
    agent.resume_argv = vec![
        "my-agent".to_string(),
        "--resume".to_string(),
        "{session}".to_string(),
    ];
    agent.integration = Some(CustomAgentIntegration::JsonHooks {
        config_dir_env: "MY_AGENT_HOME".to_string(),
        under_variable: vec![],
        default_dir: vec![".my-agent".to_string()],
        file: "settings.json".to_string(),
        schema: JsonHookSchema::NestedGroups,
        transport: HookTransport::PosixTtyWalk,
        process_name: "my-agent".to_string(),
        include_version: false,
        events: vec![HookEventMapping {
            event: "onStop".to_string(),
            state: "done".to_string(),
        }],
    });
    agent
}

#[test]
fn ids_are_validated_and_reserved_names_rejected() {
    for id in ["a", "my-agent2", "0", "a-b-c"] {
        assert!(is_valid_agent_id(id), "{id}");
    }
    for id in [
        "",
        "-a",
        "A",
        "a_b",
        "a b",
        "abcdefghijklmnopqrstuvwxyz1234567",
    ] {
        assert!(!is_valid_agent_id(id), "{id}");
    }
    for reserved in [
        "claude",
        "Claude",
        "codex",
        "claudeCode",
        "CLAUDECODE",
        "openCode",
        "agy",
    ] {
        assert!(is_reserved_agent_id(reserved), "{reserved}");
    }
    assert!(!is_reserved_agent_id("my-agent"));
    assert!(!is_reserved_agent_id("aider"));
    assert!(!is_reserved_agent_id("gemini"));
    assert!(!is_reserved_agent_id("cursor"));
    let mut agent = minimal_agent("Claude");
    assert!(validate_custom_agent(&agent).is_err());
    agent.id = "claude".to_string();
    let error = validate_custom_agent(&agent).expect_err("reserved id");
    assert!(error.contains("reserved"), "{error}");
}

#[test]
fn validation_trims_normalizes_and_deduplicates() {
    let mut agent = minimal_agent(" my-agent ");
    agent.display_name = "  My Agent  ".to_string();
    agent.icon = " robot ".to_string();
    assert!(validate_custom_agent(&agent).is_err(), "unknown icon");

    agent.icon = " bot ".to_string();
    agent.color = " #A1B2C3 ".to_string();
    agent.executables = vec![" my-agent ".into(), "my-agent".into()];
    agent.packages = vec![" @scope/pkg ".into()];
    agent.headless_flags = vec![" --json ".into(), "--json".into()];
    agent.value_options = vec![" --model ".into()];

    let normalized = validate_custom_agent(&agent).expect("valid agent");
    assert_eq!(normalized.id, "my-agent");
    assert_eq!(normalized.display_name, "My Agent");
    assert_eq!(normalized.icon, "bot");
    assert_eq!(normalized.color, "#a1b2c3");
    assert_eq!(normalized.executables, ["my-agent"]);
    assert_eq!(normalized.packages, ["@scope/pkg"]);
    assert_eq!(normalized.headless_flags, ["--json"]);
    assert_eq!(normalized.value_options, ["--model"]);
}

#[test]
fn validation_rejects_bad_display_names_tokens_and_resume_commands() {
    let mut agent = minimal_agent("my-agent");
    agent.display_name = "x".repeat(65);
    assert!(validate_custom_agent(&agent).is_err());
    agent.display_name = "line\nbreak".to_string();
    assert!(validate_custom_agent(&agent).is_err());

    agent.display_name = "My Agent".to_string();
    agent.executables = vec!["my agent".into()];
    assert!(validate_custom_agent(&agent).is_err());
    agent.executables = vec!["my-agent".into()];
    agent.packages = vec!["bad\tpackage".into()];
    assert!(validate_custom_agent(&agent).is_err());
    agent.packages.clear();
    agent.headless_subcommands = vec!["ru\nn".into()];
    assert!(validate_custom_agent(&agent).is_err());
    agent.headless_subcommands.clear();

    agent.resume_argv = vec!["my-agent".into(), "--resume".into()];
    let error = validate_custom_agent(&agent).expect_err("missing session");
    assert!(error.contains("{session}"), "{error}");
    agent.resume_argv = vec!["my agent".into(), "{session}".into()];
    assert!(validate_custom_agent(&agent).is_err());
    agent.resume_argv = vec!["my;agent".into(), "{session}".into()];
    assert!(validate_custom_agent(&agent).is_err());
    agent.resume_argv = vec!["my-agent".into(), "--resume={session}".into()];
    assert!(validate_custom_agent(&agent).is_ok());
    for metacharacter in [
        '*', '?', '(', ')', '[', ']', '{', '}', '!', '#', '~', '%', '^',
    ] {
        agent.resume_argv = vec![format!("my{metacharacter}agent"), "{session}".into()];
        assert!(validate_custom_agent(&agent).is_err(), "{metacharacter}");
    }
    agent.resume_argv = vec!["cmd".into(); 17];
    assert!(validate_custom_agent(&agent).is_err());
}

#[test]
fn json_hook_integration_is_validated_and_deduplicated() {
    let mut agent = json_hooks_agent();
    {
        let Some(CustomAgentIntegration::JsonHooks {
            config_dir_env,
            default_dir,
            file,
            events,
            ..
        }) = agent.integration.as_mut()
        else {
            panic!("json hooks");
        };
        *config_dir_env = " MY_AGENT_HOME ".to_string();
        *default_dir = vec![" .my-agent ".to_string()];
        *file = " settings.json ".to_string();
        events.push(HookEventMapping {
            event: " onStop ".to_string(),
            state: "error".to_string(),
        });
    }
    let normalized = validate_custom_agent(&agent).expect("valid hooks");
    let Some(CustomAgentIntegration::JsonHooks {
        config_dir_env,
        default_dir,
        file,
        events,
        ..
    }) = normalized.integration
    else {
        panic!("json hooks");
    };
    assert_eq!(config_dir_env, "MY_AGENT_HOME");
    assert_eq!(default_dir, [".my-agent"]);
    assert_eq!(file, "settings.json");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].state, "done");

    let mut invalid = json_hooks_agent();
    if let Some(CustomAgentIntegration::JsonHooks { config_dir_env, .. }) =
        invalid.integration.as_mut()
    {
        *config_dir_env = "1BAD".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks {
        config_dir_env,
        default_dir,
        ..
    }) = invalid.integration.as_mut()
    {
        *config_dir_env = String::new();
        *default_dir = vec!["..".to_string()];
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks {
        default_dir, file, ..
    }) = invalid.integration.as_mut()
    {
        *default_dir = vec![".my-agent".to_string()];
        *file = "../settings.json".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks { file, .. }) = invalid.integration.as_mut() {
        *file = "settings.toml".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks {
        file, process_name, ..
    }) = invalid.integration.as_mut()
    {
        *file = "settings.json".to_string();
        *process_name = "my\"agent".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks {
        file, process_name, ..
    }) = invalid.integration.as_mut()
    {
        *file = "settings.json".to_string();
        *process_name = "my\\agent".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks {
        process_name,
        events,
        ..
    }) = invalid.integration.as_mut()
    {
        *process_name = "my-agent".to_string();
        events[0].state = "sleeping".to_string();
    }
    assert!(validate_custom_agent(&invalid).is_err());
    if let Some(CustomAgentIntegration::JsonHooks { events, .. }) = invalid.integration.as_mut() {
        events[0].state = "done".to_string();
        events.clear();
    }
    assert!(validate_custom_agent(&invalid).is_err());
}

#[test]
fn plugin_integration_requires_the_report_marker_and_safe_segments() {
    let mut agent = minimal_agent("my-agent");
    agent.integration = Some(CustomAgentIntegration::PluginFile {
        config_dir_env: String::new(),
        under_variable: vec!["custom".to_string()],
        default_dir: vec![".my-agent".to_string()],
        path: vec!["plugins".to_string(), "plugin.ts".to_string()],
        content: "report(']777;tterm-agent;my-agent;done')".to_string(),
    });
    let normalized = validate_custom_agent(&agent).expect("valid plugin");
    assert_eq!(normalized.integration, agent.integration);

    if let Some(CustomAgentIntegration::PluginFile { content, .. }) = agent.integration.as_mut() {
        *content = "report('something else')".to_string();
    }
    assert!(validate_custom_agent(&agent).is_err());
    if let Some(CustomAgentIntegration::PluginFile { content, path, .. }) =
        agent.integration.as_mut()
    {
        *content = "report(']777;tterm-agent;x;done')".to_string();
        *path = vec!["plugins/escape".to_string()];
    }
    assert!(validate_custom_agent(&agent).is_err());
    if let Some(CustomAgentIntegration::PluginFile {
        path, default_dir, ..
    }) = agent.integration.as_mut()
    {
        *path = vec!["plugins".to_string()];
        *default_dir = vec![".".to_string()];
    }
    assert!(validate_custom_agent(&agent).is_err());
    if let Some(CustomAgentIntegration::PluginFile { default_dir, .. }) = agent.integration.as_mut()
    {
        *default_dir = vec![];
    }
    assert!(validate_custom_agent(&agent).is_err());
}

#[test]
fn normalization_ignores_malformed_and_mismatched_entries() {
    let valid = json!({
        "id": "my-agent",
        "displayName": "My Agent",
        "executables": ["my-agent"]
    });
    let value = json!({
        "my-agent": valid,
        "mismatch": {"id": "other", "displayName": "Other"},
        "bad-id": {"id": "bad id", "displayName": "Bad"},
        "claude": {"id": "claude", "displayName": "Claude"},
        "not-an-object": true
    });
    let agents = normalize_custom_agents(&value);
    assert_eq!(agents.keys().collect::<Vec<_>>(), ["my-agent"]);
    assert_eq!(agents["my-agent"].display_name, "My Agent");
    assert!(normalize_custom_agents(&json!(null)).is_empty());
}

#[test]
fn the_map_validator_enforces_keys_ids_and_the_count_limit() {
    let mut agents = BTreeMap::new();
    let agent = minimal_agent("my-agent");
    agents.insert("other".to_string(), agent.clone());
    let error = validate_custom_agents_map(&agents).expect_err("key mismatch");
    assert!(error.contains("does not match"), "{error}");

    agents.clear();
    agents.insert("my-agent".to_string(), agent.clone());
    assert_eq!(
        validate_custom_agents_map(&agents).expect("valid map"),
        agents
    );

    for index in 0..=MAX_CUSTOM_AGENTS {
        let id = format!("agent-{index}");
        agents.insert(id.clone(), minimal_agent(&id));
    }
    assert!(validate_custom_agents_map(&agents).is_err());
}

#[test]
fn serialized_shape_uses_camel_case_tags_and_optional_integration() {
    let agent = json_hooks_agent();
    let value = serde_json::to_value(&agent).expect("serialize agent");
    assert_eq!(value["displayName"], "My Agent");
    assert_eq!(value["resumeArgv"][2], "{session}");
    assert_eq!(value["integration"]["kind"], "jsonHooks");
    assert_eq!(value["integration"]["configDirEnv"], "MY_AGENT_HOME");
    assert_eq!(value["integration"]["defaultDir"][0], ".my-agent");
    assert_eq!(value["integration"]["schema"], "nestedGroups");
    assert_eq!(value["integration"]["transport"], "posixTtyWalk");

    let mut minimal = minimal_agent("plain");
    minimal.integration = None;
    let value = serde_json::to_value(&minimal).expect("serialize minimal");
    assert!(value.get("integration").is_none());
    let reparsed: CustomAgent = serde_json::from_value(value).expect("deserialize minimal");
    assert_eq!(reparsed, minimal);
}
