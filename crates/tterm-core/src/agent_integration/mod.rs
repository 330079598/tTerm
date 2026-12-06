//! Hooks and plugins tTerm installs into AI coding agents so they report what
//! they are doing (working, waiting for the user, done) to the terminal they
//! run in, as `OSC 777 ; tterm-agent ; <agent> ; <state> BEL`. The report
//! adds `; <session>; direct|broadcast; <percent-encoded-cwd>` when metadata is
//! available. Only a direct report establishes a tab's resume session. It
//! travels with the agent's own output, so it reaches tTerm from a local
//! shell and over SSH alike; terminals that do not know it ignore it.
//!
//! States: `processing`, `waiting` (for the user's permission or answer),
//! `done`, `error`, `idle` (stopped by the user, nothing to announce) and
//! `ended` (the agent quit).

mod claude_code;
mod codex;
#[cfg(windows)]
pub mod console_report;
mod hook_input;
mod hooks;
mod json;
mod plugin_file;
pub mod remote;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agent_integration::hooks::HookSet;
use crate::agent_integration::plugin_file::PluginFile;

/// Every hook command and plugin tTerm installs contains this, and nothing
/// else should.
const REPORT_MARKER: &str = "]777;tterm-agent;";

/// Runs tTerm as an agent's hook on Windows: `--agent-report <agent> <state>`.
const REPORT_ARG: &str = "--agent-report";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Agent {
    ClaudeCode,
    Codex,
    OpenCode,
    Pi,
}

pub const AGENTS: [Agent; 4] = [Agent::ClaudeCode, Agent::Codex, Agent::OpenCode, Agent::Pi];

/// How tTerm reaches into an agent.
enum Integration {
    /// Hooks merged into the agent's JSON settings file.
    Hooks(HookSet),
    /// A file of tTerm's own the agent loads.
    Plugin(PluginFile),
}

/// Where an agent keeps its configuration and how tTerm hooks into it.
struct AgentSpec {
    /// The settings key for a config directory chosen by hand.
    key: &'static str,
    /// The variable that moves the config directory, and the path under it.
    variable: &'static str,
    under_variable: &'static [&'static str],
    /// The config directory under the home directory otherwise.
    default_dir: &'static [&'static str],
    integration: Integration,
}

impl Agent {
    /// The settings key for a config directory chosen by hand, the same key
    /// `agent_config_dirs` stores it under.
    pub fn key(self) -> &'static str {
        self.spec().key
    }

    /// The agent's name as the settings page shows it, which the messages
    /// about an agent on a server interpolate as `{{agent}}`.
    pub fn display_name(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::OpenCode => "OpenCode",
            Agent::Pi => "pi",
        }
    }

    fn spec(self) -> AgentSpec {
        match self {
            Agent::ClaudeCode => AgentSpec {
                key: "claudeCode",
                variable: "CLAUDE_CONFIG_DIR",
                under_variable: &[],
                default_dir: &[".claude"],
                integration: Integration::Hooks(claude_code::HOOKS),
            },
            Agent::Codex => AgentSpec {
                key: "codex",
                variable: "CODEX_HOME",
                under_variable: &[],
                default_dir: &[".codex"],
                integration: Integration::Hooks(codex::HOOKS),
            },
            // OpenCode 2 loads TUI plugins from folders under `plugins`;
            // OpenCode 1 only loads loose files there, so it skips this one.
            // It uses `~/.config` on every platform.
            Agent::OpenCode => AgentSpec {
                key: "openCode",
                variable: "XDG_CONFIG_HOME",
                under_variable: &["opencode"],
                default_dir: &[".config", "opencode"],
                integration: Integration::Plugin(PluginFile {
                    path: &["plugins", "tterm-agent", "tui.js"],
                    content: include_str!("opencode_tui.js"),
                }),
            },
            Agent::Pi => AgentSpec {
                key: "pi",
                variable: "PI_CODING_AGENT_DIR",
                under_variable: &[],
                default_dir: &[".pi", "agent"],
                integration: Integration::Plugin(PluginFile {
                    path: &["extensions", "tterm-agent.ts"],
                    content: include_str!("pi_extension.ts"),
                }),
            },
        }
    }
}

impl AgentSpec {
    /// The spec for an agent on an SSH host, where Codex's Windows hook,
    /// which runs this computer's tTerm, has nothing to run.
    fn for_remote(mut self) -> Self {
        if let Integration::Hooks(hooks) = &mut self.integration {
            hooks.command_windows = None;
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntegrationState {
    NotInstalled,
    Installed,
    /// Hooks from another tTerm version, or edited by hand.
    Outdated,
}

/// How tTerm found the agent's config directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConfigSource {
    /// Chosen in tTerm's settings.
    Setting,
    /// The agent's environment variable, set for tTerm or in the shell.
    Environment,
    Default,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntegrationKind {
    /// Merged into a settings file of the agent's.
    Hooks,
    /// A file of tTerm's own.
    Plugin,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIntegrationStatus {
    pub agent: Agent,
    pub kind: IntegrationKind,
    pub state: IntegrationState,
    /// The agent's config directory exists: it has run on this computer.
    pub detected: bool,
    pub config_dir: String,
    /// The file tTerm changes.
    pub config_path: String,
    pub config_source: ConfigSource,
    /// What tTerm adds to that file.
    pub preview: String,
    /// Why the file could not be read.
    pub error: Option<String>,
}

/// The directory chosen in tTerm's settings, else the agent's variable from
/// tTerm's environment or the user's shell, else its default. The first two
/// must be absolute: a relative one depends on where the agent starts.
fn config_dir(spec: &AgentSpec) -> Option<(PathBuf, ConfigSource)> {
    let config = crate::config::load_config_file().unwrap_or_default();
    let custom = config
        .agent_config_dirs
        .get(spec.key)
        .map(|dir| crate::profiles::parser::paths::expand_home_path(dir))
        .filter(|dir| dir.is_absolute());
    if let Some(dir) = custom {
        return Some((dir, ConfigSource::Setting));
    }
    let from_environment = std::env::var(spec.variable)
        .ok()
        .filter(|dir| !dir.trim().is_empty())
        .or_else(|| crate::core::login_shell::variable(spec.variable))
        .map(|dir| crate::profiles::parser::paths::expand_home_path(&dir))
        .filter(|dir| dir.is_absolute());
    if let Some(dir) = from_environment {
        return Some((join(dir, spec.under_variable), ConfigSource::Environment));
    }
    crate::profiles::parser::paths::home_dir()
        .map(|home| (join(home, spec.default_dir), ConfigSource::Default))
}

fn join(base: PathBuf, parts: &[&str]) -> PathBuf {
    parts.iter().fold(base, |path, part| path.join(part))
}

fn target_path(spec: &AgentSpec, dir: &Path) -> PathBuf {
    match &spec.integration {
        Integration::Hooks(hooks) => dir.join(hooks.file),
        Integration::Plugin(plugin) => join(dir.to_path_buf(), plugin.path),
    }
}

fn read_state(spec: &AgentSpec, path: &Path) -> Result<IntegrationState, String> {
    match &spec.integration {
        Integration::Hooks(hooks) => json::read_object(path).map(|file| hooks.state(&file)),
        Integration::Plugin(plugin) => plugin.state(path),
    }
}

/// Where an agent's integration lives, as the user sees it.
struct Location {
    dir: String,
    /// The file tTerm changes.
    path: String,
    source: ConfigSource,
}

/// The status of `agent`'s integration at `location`, if there is one, in
/// `state`; an error reads as not installed, with the error beside it.
fn status_of(
    agent: Agent,
    spec: &AgentSpec,
    location: Option<Location>,
    state: Result<IntegrationState, String>,
    detected: bool,
) -> AgentIntegrationStatus {
    let (state, error) = match state {
        Ok(state) => (state, None),
        Err(error) => (IntegrationState::NotInstalled, Some(error)),
    };
    let (kind, preview) = match &spec.integration {
        Integration::Hooks(hooks) => (IntegrationKind::Hooks, json::to_text(&hooks.preview())),
        Integration::Plugin(plugin) => (IntegrationKind::Plugin, plugin.content.to_string()),
    };
    let (config_dir, config_path, config_source) = match location {
        Some(location) => (location.dir, location.path, location.source),
        None => (String::new(), String::new(), ConfigSource::Default),
    };
    AgentIntegrationStatus {
        agent,
        kind,
        state,
        detected,
        config_dir,
        config_path,
        config_source,
        preview,
        error,
    }
}

pub fn status(agent: Agent) -> AgentIntegrationStatus {
    let spec = agent.spec();
    let Some((dir, source)) = config_dir(&spec) else {
        let state = Err("No home directory".to_string());
        return status_of(agent, &spec, None, state, false);
    };
    let path = target_path(&spec, &dir);
    let state = read_state(&spec, &path);
    let location = Location {
        dir: dir.display().to_string(),
        path: path.display().to_string(),
        source,
    };
    status_of(agent, &spec, Some(location), state, dir.is_dir())
}

pub fn change(agent: Agent, install: bool) -> Result<AgentIntegrationStatus, String> {
    let spec = agent.spec();
    let (dir, _) = config_dir(&spec).ok_or("No home directory")?;
    let path = target_path(&spec, &dir);
    match &spec.integration {
        Integration::Hooks(hooks) => {
            let current = json::read_object(&path)?;
            let mut settings = current.clone();
            if install {
                hooks.install(&mut settings)?;
            } else {
                hooks.uninstall(&mut settings);
            }
            // Removing nothing must not create the file.
            if settings != current {
                json::write_object(&path, &settings)?;
            }
        }
        Integration::Plugin(plugin) if install => plugin.install(&path)?,
        Integration::Plugin(plugin) => plugin.uninstall(&path)?,
    }
    Ok(status(agent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keys_match_the_agents_names() {
        for agent in AGENTS {
            let name = serde_json::to_value(agent).unwrap();
            assert_eq!(name.as_str(), Some(agent.spec().key));
            assert_eq!(name.as_str(), Some(agent.key()));
        }
    }

    #[test]
    fn every_agent_is_named_the_way_the_settings_page_names_it() {
        assert_eq!(Agent::ClaudeCode.display_name(), "Claude Code");
        assert_eq!(Agent::Codex.display_name(), "Codex");
        assert_eq!(Agent::OpenCode.display_name(), "OpenCode");
        assert_eq!(Agent::Pi.display_name(), "pi");
    }

    #[test]
    fn the_config_directory_keys_are_the_ones_the_settings_store() {
        assert_eq!(Agent::ClaudeCode.key(), "claudeCode");
        assert_eq!(Agent::Codex.key(), "codex");
        assert_eq!(Agent::OpenCode.key(), "openCode");
        assert_eq!(Agent::Pi.key(), "pi");
    }

    #[test]
    fn a_status_exposes_what_the_settings_page_shows() {
        let status = status_of(
            Agent::Codex,
            &Agent::Codex.spec(),
            Some(Location {
                dir: "/home/me/.codex".to_string(),
                path: "/home/me/.codex/config.toml".to_string(),
                source: ConfigSource::Setting,
            }),
            Ok(IntegrationState::Installed),
            true,
        );
        assert_eq!(status.agent, Agent::Codex);
        assert_eq!(status.kind, IntegrationKind::Hooks);
        assert_eq!(status.state, IntegrationState::Installed);
        assert!(status.detected);
        assert_eq!(status.config_dir, "/home/me/.codex");
        assert_eq!(status.config_path, "/home/me/.codex/config.toml");
        assert_eq!(status.config_source, ConfigSource::Setting);
        assert!(status.error.is_none());
    }

    #[test]
    fn plugins_report_to_tterm() {
        for agent in AGENTS {
            if let Integration::Plugin(plugin) = agent.spec().integration {
                assert!(plugin.content.contains(REPORT_MARKER));
            }
        }
    }
}
