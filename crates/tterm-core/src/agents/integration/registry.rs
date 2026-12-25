//! The catalog of agents tTerm knows how to integrate with, built-in and
//! user-defined. Everything the settings page, hooks, command recognition and
//! resume need about an agent comes from one spec.

use std::collections::BTreeMap;

use crate::agents::custom::CustomAgent;
use crate::agents::custom::CustomAgentIntegration;
use crate::agents::custom::HookTransport;
use crate::agents::custom::JsonHookSchema;
use crate::agents::integration::AgentNote;
use crate::agents::integration::hooks::HookCommand;
use crate::agents::integration::hooks::HookSet;
use crate::agents::integration::hooks::HookWindowsCommand;
use crate::agents::integration::plugin_file::PluginFile;

/// How tTerm reaches into an agent.
#[derive(Clone)]
pub(super) enum Integration {
    /// Hooks merged into the agent's JSON settings file.
    Hooks(HookSet),
    /// A file of tTerm's own the agent loads.
    Plugin(PluginFile),
    /// The agent has no automatic integration; the user copies the protocol.
    Manual,
}

/// Everything tTerm knows about one agent.
#[derive(Clone)]
pub(super) struct AgentSpec {
    /// The key settings and reports use for this agent.
    pub key: String,
    /// The identifier agents report through OSC 777.
    pub id: String,
    pub display_name: String,
    pub icon: String,
    pub color: String,
    pub builtin: bool,
    pub note: Option<AgentNote>,
    /// The variable that moves the config directory, when there is one.
    pub variable: String,
    /// Path segments added when the directory comes from the variable.
    pub under_variable: Vec<String>,
    /// Path segments under the home directory otherwise.
    pub default_dir: Vec<String>,
    pub integration: Integration,
    pub reports_stops: bool,
    pub prefer_report_cwd: bool,
    pub resume_argv: Vec<String>,
    pub executables: Vec<String>,
    pub headless_subcommands: Vec<String>,
    pub headless_flags: Vec<String>,
    pub value_options: Vec<String>,
}

impl AgentSpec {
    /// The spec for an agent on an SSH host, where Codex's Windows hook,
    /// which runs this computer's tTerm, has nothing to run.
    pub(super) fn for_remote(mut self) -> Self {
        if let Integration::Hooks(hooks) = &mut self.integration {
            hooks.command_windows = None;
        }
        self
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

fn events(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(event, state)| ((*event).to_string(), (*state).to_string()))
        .collect()
}

struct SpecMeta<'a> {
    key: &'a str,
    id: &'a str,
    display_name: &'a str,
    icon: &'a str,
    color: &'a str,
    note: Option<AgentNote>,
    variable: &'a str,
    under_variable: &'a [&'a str],
    default_dir: &'a [&'a str],
}

fn spec(meta: SpecMeta<'_>, integration: Integration) -> AgentSpec {
    AgentSpec {
        key: meta.key.to_string(),
        id: meta.id.to_string(),
        display_name: meta.display_name.to_string(),
        icon: meta.icon.to_string(),
        color: meta.color.to_string(),
        builtin: true,
        note: meta.note,
        variable: meta.variable.to_string(),
        under_variable: strings(meta.under_variable),
        default_dir: strings(meta.default_dir),
        integration,
        reports_stops: false,
        prefer_report_cwd: false,
        resume_argv: Vec::new(),
        executables: Vec::new(),
        headless_subcommands: Vec::new(),
        headless_flags: Vec::new(),
        value_options: Vec::new(),
    }
}

fn claude_spec() -> AgentSpec {
    let hooks = HookSet {
        file: "settings.json".to_string(),
        root_key: "hooks".to_string(),
        events: events(&[
            ("UserPromptSubmit", "processing"),
            ("PostToolUse", "processing"),
            ("PostToolUseFailure", "processing"),
            ("ElicitationResult", "processing"),
            ("PermissionRequest", "waiting"),
            ("Elicitation", "waiting"),
            ("Stop", "done"),
            ("StopFailure", "error"),
            ("SessionEnd", "ended"),
        ]),
        schema: JsonHookSchema::NestedGroups,
        include_version: false,
        include_type_in_flat: false,
        command: HookCommand {
            agent_id: "claude".to_string(),
            transport: HookTransport::ClaudeTerminalSequence,
            process_name: String::new(),
        },
        command_windows: None,
    };
    let mut spec = spec(
        SpecMeta {
            key: "claudeCode",
            id: "claude",
            display_name: "Claude Code",
            icon: "agent:claude",
            color: "#d97757",
            note: None,
            variable: "CLAUDE_CONFIG_DIR",
            under_variable: &[],
            default_dir: &[".claude"],
        },
        Integration::Hooks(hooks),
    );
    spec.resume_argv = strings(&["claude", "--resume", "{session}"]);
    spec
}

fn codex_spec() -> AgentSpec {
    let hooks = HookSet {
        file: "hooks.json".to_string(),
        root_key: "hooks".to_string(),
        events: events(&[
            ("UserPromptSubmit", "processing"),
            ("PostToolUse", "processing"),
            ("PermissionRequest", "waiting"),
            ("Stop", "done"),
            ("Interrupt", "idle"),
            ("SessionEnd", "ended"),
        ]),
        schema: JsonHookSchema::NestedGroups,
        include_version: false,
        include_type_in_flat: false,
        command: HookCommand {
            agent_id: "codex".to_string(),
            transport: HookTransport::PosixTtyWalk,
            process_name: "codex".to_string(),
        },
        command_windows: if cfg!(windows) {
            Some(HookWindowsCommand::AgentReport {
                agent_id: "codex".to_string(),
            })
        } else {
            None
        },
    };
    let mut spec = spec(
        SpecMeta {
            key: "codex",
            id: "codex",
            display_name: "Codex",
            icon: "agent:codex",
            color: "",
            note: Some(AgentNote::Codex),
            variable: "CODEX_HOME",
            under_variable: &[],
            default_dir: &[".codex"],
        },
        Integration::Hooks(hooks),
    );
    spec.reports_stops = true;
    spec.resume_argv = strings(&["codex", "resume", "{session}"]);
    spec
}

fn opencode_spec() -> AgentSpec {
    let plugin = PluginFile {
        path: strings(&["plugins", "tterm-agent", "tui.js"]),
        content: include_str!("opencode_tui.js").to_string(),
    };
    let mut spec = spec(
        SpecMeta {
            key: "openCode",
            id: "opencode",
            display_name: "OpenCode",
            icon: "agent:opencode",
            color: "",
            note: Some(AgentNote::OpenCode),
            variable: "XDG_CONFIG_HOME",
            under_variable: &["opencode"],
            default_dir: &[".config", "opencode"],
        },
        Integration::Plugin(plugin),
    );
    spec.reports_stops = true;
    spec.prefer_report_cwd = true;
    spec.resume_argv = strings(&["opencode", "--session", "{session}"]);
    spec
}

fn pi_spec() -> AgentSpec {
    let plugin = PluginFile {
        path: strings(&["extensions", "tterm-agent.ts"]),
        content: include_str!("pi_extension.ts").to_string(),
    };
    let mut spec = spec(
        SpecMeta {
            key: "pi",
            id: "pi",
            display_name: "pi",
            icon: "agent:pi",
            color: "",
            note: None,
            variable: "PI_CODING_AGENT_DIR",
            under_variable: &[],
            default_dir: &[".pi", "agent"],
        },
        Integration::Plugin(plugin),
    );
    spec.reports_stops = true;
    spec.prefer_report_cwd = true;
    spec.resume_argv = strings(&["pi", "--session-id", "{session}"]);
    spec
}

fn agy_spec() -> AgentSpec {
    let hooks = HookSet {
        file: "hooks.json".to_string(),
        root_key: "tterm-agent".to_string(),
        events: events(&[
            ("SessionStart", "idle"),
            ("PreInvocation", "processing"),
            ("Stop", "done"),
        ]),
        schema: JsonHookSchema::FlatCommands,
        include_version: false,
        include_type_in_flat: true,
        command: HookCommand {
            agent_id: "agy".to_string(),
            transport: HookTransport::PosixTtyWalkJsonStdout,
            process_name: "agy".to_string(),
        },
        command_windows: None,
    };
    let mut spec = spec(
        SpecMeta {
            key: "agy",
            id: "agy",
            display_name: "Antigravity CLI",
            icon: "agent:agy",
            color: "#3186ff",
            note: None,
            variable: "",
            under_variable: &[],
            default_dir: &[".gemini", "config"],
        },
        Integration::Hooks(hooks),
    );
    spec.prefer_report_cwd = true;
    spec.resume_argv = strings(&["agy", "--conversation", "{session}"]);
    spec.executables = strings(&["agy"]);
    spec.headless_subcommands = strings(&[
        "acp",
        "agents",
        "agent",
        "changelog",
        "conversations",
        "help",
        "install",
        "login",
        "logout",
        "mcp",
        "mic-serve",
        "models",
        "plugin",
        "plugins",
        "remote-control",
        "update",
    ]);
    spec.headless_flags = strings(&["-p", "--print", "--prompt"]);
    spec.value_options = strings(&[
        "--mode",
        "--model",
        "--effort",
        "--agent",
        "--add-dir",
        "--conversation",
        "-i",
        "--prompt-interactive",
        "--output-format",
        "--input-format",
        "--json-schema",
        "--print-timeout",
        "--settings",
        "--project",
        "--log-file",
    ]);
    spec
}

/// The five built-in agents in settings order.
pub(super) fn builtin_specs() -> Vec<AgentSpec> {
    vec![
        claude_spec(),
        codex_spec(),
        opencode_spec(),
        pi_spec(),
        agy_spec(),
    ]
}

/// Every built-in agent followed by the validated custom agents.
pub(super) fn specs(custom_agents: &BTreeMap<String, CustomAgent>) -> Vec<AgentSpec> {
    let mut specs = builtin_specs();
    specs.extend(custom_agents.values().map(custom_spec));
    specs
}

/// The spec stored under `key`, built-in or custom.
pub(super) fn find_spec(
    key: &str,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<AgentSpec> {
    specs(custom_agents)
        .into_iter()
        .find(|spec| spec.key == key)
}

fn custom_spec(agent: &CustomAgent) -> AgentSpec {
    let (integration, variable, under_variable, default_dir) = custom_integration(agent);
    AgentSpec {
        key: agent.id.clone(),
        id: agent.id.clone(),
        display_name: agent.display_name.clone(),
        icon: if agent.icon.is_empty() {
            "bot".to_string()
        } else {
            agent.icon.clone()
        },
        color: agent.color.clone(),
        builtin: false,
        note: None,
        variable,
        under_variable,
        default_dir,
        integration,
        reports_stops: agent.reports_stops,
        prefer_report_cwd: agent.prefer_report_cwd,
        resume_argv: agent.resume_argv.clone(),
        executables: agent.executables.clone(),
        headless_subcommands: agent.headless_subcommands.clone(),
        headless_flags: agent.headless_flags.clone(),
        value_options: agent.value_options.clone(),
    }
}

fn custom_integration(agent: &CustomAgent) -> (Integration, String, Vec<String>, Vec<String>) {
    match &agent.integration {
        Some(CustomAgentIntegration::JsonHooks {
            config_dir_env,
            under_variable,
            default_dir,
            file,
            schema,
            transport,
            process_name,
            include_version,
            events,
        }) => {
            let process_name = if process_name.is_empty() {
                agent.id.clone()
            } else {
                process_name.clone()
            };
            let hooks = HookSet {
                file: file.clone(),
                root_key: "hooks".to_string(),
                events: events
                    .iter()
                    .map(|mapping| (mapping.event.clone(), mapping.state.clone()))
                    .collect(),
                schema: schema.clone(),
                include_version: *include_version,
                include_type_in_flat: false,
                command: HookCommand {
                    agent_id: agent.id.clone(),
                    transport: transport.clone(),
                    process_name,
                },
                command_windows: None,
            };
            (
                Integration::Hooks(hooks),
                config_dir_env.clone(),
                under_variable.clone(),
                default_dir.clone(),
            )
        }
        Some(CustomAgentIntegration::PluginFile {
            config_dir_env,
            under_variable,
            default_dir,
            path,
            content,
        }) => (
            Integration::Plugin(PluginFile {
                path: path.clone(),
                content: content.clone(),
            }),
            config_dir_env.clone(),
            under_variable.clone(),
            default_dir.clone(),
        ),
        None => (Integration::Manual, String::new(), Vec::new(), Vec::new()),
    }
}

#[cfg(test)]
mod tests;
