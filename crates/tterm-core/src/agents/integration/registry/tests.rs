use std::collections::BTreeMap;

use super::*;
use crate::agents::custom::HookEventMapping;

fn custom_json_hooks() -> CustomAgent {
    CustomAgent {
        id: "my-agent".to_string(),
        display_name: "My Agent".to_string(),
        icon: "rocket".to_string(),
        color: "#aabbcc".to_string(),
        executables: vec!["my-agent".to_string()],
        packages: vec!["@example/my-agent".to_string()],
        headless_subcommands: vec!["run".to_string()],
        headless_flags: vec!["-p".to_string()],
        value_options: vec!["--model".to_string()],
        reports_stops: true,
        prefer_report_cwd: true,
        resume_argv: vec![
            "my-agent".to_string(),
            "--resume".to_string(),
            "{session}".to_string(),
        ],
        integration: Some(CustomAgentIntegration::JsonHooks {
            config_dir_env: "MY_AGENT_HOME".to_string(),
            under_variable: Vec::new(),
            default_dir: vec![".my-agent".to_string()],
            file: "settings.json".to_string(),
            schema: JsonHookSchema::FlatCommands,
            transport: HookTransport::PosixTtyWalk,
            process_name: String::new(),
            include_version: true,
            events: vec![
                HookEventMapping {
                    event: "onStart".to_string(),
                    state: "processing".to_string(),
                },
                HookEventMapping {
                    event: "onStop".to_string(),
                    state: "done".to_string(),
                },
            ],
        }),
    }
}

fn custom_plugin() -> CustomAgent {
    CustomAgent {
        id: "plugin-agent".to_string(),
        display_name: "Plugin Agent".to_string(),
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
        integration: Some(CustomAgentIntegration::PluginFile {
            config_dir_env: "PLUGIN_HOME".to_string(),
            under_variable: vec!["config".to_string()],
            default_dir: vec![".plugin".to_string()],
            path: vec!["plugins".to_string(), "agent.js".to_string()],
            content: "report(']777;tterm-agent;plugin-agent;done')".to_string(),
        }),
    }
}

#[test]
fn builtins_carry_their_metadata_and_transports() {
    let specs = builtin_specs();
    let by_key: BTreeMap<&str, &AgentSpec> =
        specs.iter().map(|spec| (spec.key.as_str(), spec)).collect();
    let claude = by_key["claudeCode"];
    assert_eq!(claude.id, "claude");
    assert_eq!(claude.icon, "agent:claude");
    assert_eq!(claude.color, "#d97757");
    assert_eq!(claude.default_dir, [".claude"]);
    assert_eq!(claude.resume_argv, ["claude", "--resume", "{session}"]);
    assert!(matches!(claude.integration, Integration::Hooks(_)));

    let codex = by_key["codex"];
    assert_eq!(codex.note, Some(AgentNote::Codex));
    assert!(codex.reports_stops);
    assert_eq!(codex.resume_argv, ["codex", "resume", "{session}"]);

    let opencode = by_key["openCode"];
    assert_eq!(opencode.under_variable, ["opencode"]);
    assert!(opencode.prefer_report_cwd);
    assert!(matches!(opencode.integration, Integration::Plugin(_)));

    let agy = by_key["agy"];
    assert_eq!(agy.id, "agy");
    assert_eq!(agy.display_name, "Antigravity CLI");
    assert_eq!(agy.icon, "agent:agy");
    assert_eq!(agy.color, "#3186ff");
    assert_eq!(agy.default_dir, [".gemini", "config"]);
    assert!(agy.prefer_report_cwd);
    assert!(!agy.reports_stops);
    assert_eq!(agy.resume_argv, ["agy", "--conversation", "{session}"]);
    assert_eq!(agy.executables, ["agy"]);
    assert_eq!(agy.headless_flags, ["-p", "--print", "--prompt"]);
    let Integration::Hooks(agy_hooks) = &agy.integration else {
        panic!("agy takes hooks")
    };
    assert_eq!(agy_hooks.file, "hooks.json");
    assert_eq!(agy_hooks.root_key, "tterm-agent");
    assert_eq!(agy_hooks.schema, JsonHookSchema::FlatCommands);
    assert!(!agy_hooks.include_version);
    assert!(agy_hooks.include_type_in_flat);
    assert_eq!(agy_hooks.command.agent_id, "agy");
    assert_eq!(
        agy_hooks.command.transport,
        HookTransport::PosixTtyWalkJsonStdout
    );
    assert_eq!(agy_hooks.command.process_name, "agy");
    assert!(!by_key.contains_key("aider"));
    assert!(!by_key.contains_key("gemini"));
    assert!(!by_key.contains_key("cursor"));
}

#[test]
fn custom_agents_convert_into_specs_for_each_integration_kind() {
    let mut agents = BTreeMap::new();
    agents.insert("my-agent".to_string(), custom_json_hooks());
    agents.insert("plugin-agent".to_string(), custom_plugin());
    let specs = specs(&agents);
    let hooks_spec = specs
        .iter()
        .find(|spec| spec.key == "my-agent")
        .expect("custom hooks spec");
    assert!(!hooks_spec.builtin);
    assert_eq!(hooks_spec.icon, "rocket");
    assert_eq!(hooks_spec.variable, "MY_AGENT_HOME");
    assert!(hooks_spec.reports_stops);
    assert!(hooks_spec.prefer_report_cwd);
    assert_eq!(hooks_spec.resume_argv.len(), 3);
    let Integration::Hooks(hooks) = &hooks_spec.integration else {
        panic!()
    };
    assert_eq!(hooks.file, "settings.json");
    assert_eq!(hooks.schema, JsonHookSchema::FlatCommands);
    assert!(hooks.include_version);
    assert_eq!(hooks.command.agent_id, "my-agent");
    assert_eq!(hooks.command.process_name, "my-agent");

    let plugin_spec = specs
        .iter()
        .find(|spec| spec.key == "plugin-agent")
        .expect("custom plugin spec");
    assert_eq!(plugin_spec.icon, "bot");
    let Integration::Plugin(plugin) = &plugin_spec.integration else {
        panic!()
    };
    assert_eq!(plugin.path, ["plugins", "agent.js"]);
    assert_eq!(plugin_spec.under_variable, ["config"]);
}

#[test]
fn manual_custom_agents_have_no_files() {
    let agent = CustomAgent {
        integration: None,
        ..custom_plugin()
    };
    let mut agents = BTreeMap::new();
    agents.insert(agent.id.clone(), agent);
    let specs = specs(&agents);
    let manual = specs
        .iter()
        .find(|spec| spec.key == "plugin-agent")
        .expect("manual spec");
    assert!(matches!(manual.integration, Integration::Manual));
    assert_eq!(manual.display_name, "Plugin Agent");
}

#[test]
fn remote_specs_never_carry_windows_commands() {
    for spec in builtin_specs() {
        let remote = spec.for_remote();
        if let Integration::Hooks(hooks) = remote.integration {
            assert!(hooks.command_windows.is_none());
        }
    }
}
