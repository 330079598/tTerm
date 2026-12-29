//! Hooks and plugins tTerm installs into AI coding agents so they report what
//! they are doing (working, waiting for the user, done) to the terminal they
//! run in, as `OSC 777 ; tterm-agent ; <agent> ; <state> BEL`. The report
//! adds `; <session>; direct|broadcast; <percent-encoded-cwd>` when metadata is
//! available. A direct report establishes a tab's resume session, and a
//! broadcast report does so for a uniquely claimed resumable agent. It
//! travels with the agent's own output, so it reaches tTerm from a local
//! shell and over SSH alike; terminals that do not know it ignore it.
//!
//! States: `processing`, `waiting` (for the user's permission or answer),
//! `done`, `error`, `idle` (stopped by the user, nothing to announce) and
//! `ended` (the agent quit).

pub mod cli_report;
#[cfg(windows)]
pub mod console_report;
mod hook_input;
mod hooks;
pub(crate) mod json;
mod plugin_file;
mod registry;
pub mod remote;
pub mod transport;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::agents::custom::CustomAgent;
use crate::agents::integration::registry::AgentSpec;
use crate::agents::integration::registry::Integration;
use crate::agents::integration::registry::find_spec;
use crate::agents::integration::registry::specs;

/// Every hook command and plugin tTerm installs contains this, and nothing
/// else should.
pub(crate) const REPORT_MARKER: &str = "]777;tterm-agent;";

/// Runs tTerm as an agent's hook: `--agent-report <agent> <state>`.
pub(crate) const REPORT_ARG: &str = "--agent-report";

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

/// How tTerm integrates with an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IntegrationKind {
    /// Merged into a settings file of the agent's.
    Hooks,
    /// A file of tTerm's own.
    Plugin,
    /// The agent reports through the documented protocol only.
    Manual,
}

/// The extra note the settings page shows beside an agent's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentNote {
    Codex,
    OpenCode,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIntegrationStatus {
    /// The settings key, unique across built-in and custom agents.
    pub key: String,
    /// The lowercase identifier the agent reports through OSC 777.
    pub id: String,
    pub display_name: String,
    pub icon: String,
    pub color: String,
    pub builtin: bool,
    pub note: Option<AgentNote>,
    pub kind: IntegrationKind,
    pub state: IntegrationState,
    /// The agent's config directory exists: it has run on this computer.
    pub detected: bool,
    pub config_dir: String,
    /// The file tTerm changes.
    pub config_path: String,
    pub config_source: ConfigSource,
    /// What tTerm adds to that file, or the manual protocol snippet.
    pub preview: String,
    /// Why the file could not be read.
    pub error: Option<String>,
}

/// The directory chosen in tTerm's settings, else the agent's variable from
/// tTerm's environment or the user's shell, else its default. The first two
/// must be absolute: a relative one depends on where the agent starts.
fn config_dir(
    spec: &AgentSpec,
    config: &crate::config::AppConfig,
) -> Option<(PathBuf, ConfigSource)> {
    let custom = config
        .agent_config_dirs
        .get(&spec.key)
        .map(|dir| crate::profiles::parser::paths::expand_home_path(dir))
        .filter(|dir| dir.is_absolute());
    if let Some(dir) = custom {
        return Some((dir, ConfigSource::Setting));
    }
    if !spec.variable.is_empty() {
        let from_environment = std::env::var(&spec.variable)
            .ok()
            .filter(|dir| !dir.trim().is_empty())
            .or_else(|| crate::core::login_shell::variable(&spec.variable))
            .map(|dir| crate::profiles::parser::paths::expand_home_path(&dir))
            .filter(|dir| dir.is_absolute());
        if let Some(dir) = from_environment {
            return Some((join(dir, &spec.under_variable), ConfigSource::Environment));
        }
    }
    crate::profiles::parser::paths::home_dir()
        .map(|home| (join(home, &spec.default_dir), ConfigSource::Default))
}

fn join(base: PathBuf, parts: &[String]) -> PathBuf {
    parts.iter().fold(base, |path, part| path.join(part))
}

fn target_path(spec: &AgentSpec, dir: &Path) -> PathBuf {
    match &spec.integration {
        Integration::Hooks(hooks) => dir.join(&hooks.file),
        Integration::Plugin(plugin) => join(dir.to_path_buf(), &plugin.path),
        Integration::Manual => dir.to_path_buf(),
    }
}

fn read_state(spec: &AgentSpec, path: &Path) -> Result<IntegrationState, String> {
    match &spec.integration {
        Integration::Hooks(hooks) => json::read_object(path).and_then(|file| hooks.state(&file)),
        Integration::Plugin(plugin) => plugin.state(path),
        Integration::Manual => Ok(IntegrationState::NotInstalled),
    }
}

/// Where an agent's integration lives, as the user sees it.
struct Location {
    dir: String,
    /// The file tTerm changes.
    path: String,
    source: ConfigSource,
}

/// The status of `spec`'s integration at `location`, in `state`; an error
/// reads as not installed, with the error beside it.
fn status_of(
    spec: &AgentSpec,
    location: Option<Location>,
    state: Result<IntegrationState, String>,
    detected: bool,
) -> AgentIntegrationStatus {
    if matches!(spec.integration, Integration::Manual) {
        return AgentIntegrationStatus {
            key: spec.key.clone(),
            id: spec.id.clone(),
            display_name: spec.display_name.clone(),
            icon: spec.icon.clone(),
            color: spec.color.clone(),
            builtin: spec.builtin,
            note: spec.note,
            kind: IntegrationKind::Manual,
            state: IntegrationState::NotInstalled,
            detected: false,
            config_dir: String::new(),
            config_path: String::new(),
            config_source: ConfigSource::Default,
            preview: transport::protocol_snippet(&spec.id),
            error: None,
        };
    }
    let (state, mut error) = match state {
        Ok(state) => (state, None),
        Err(error) => (IntegrationState::NotInstalled, Some(error)),
    };
    let (kind, preview) = match &spec.integration {
        Integration::Hooks(hooks) => {
            let preview = hooks.preview().map(|object| json::to_text(&object));
            (IntegrationKind::Hooks, preview)
        }
        Integration::Plugin(plugin) => (IntegrationKind::Plugin, Ok(plugin.content.clone())),
        Integration::Manual => (IntegrationKind::Manual, Ok(String::new())),
    };
    let preview = match preview {
        Ok(preview) => preview,
        Err(message) => {
            if error.is_none() {
                error = Some(message);
            }
            String::new()
        }
    };
    let (config_dir, config_path, config_source) = match location {
        Some(location) => (location.dir, location.path, location.source),
        None => (String::new(), String::new(), ConfigSource::Default),
    };
    AgentIntegrationStatus {
        key: spec.key.clone(),
        id: spec.id.clone(),
        display_name: spec.display_name.clone(),
        icon: spec.icon.clone(),
        color: spec.color.clone(),
        builtin: spec.builtin,
        note: spec.note,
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

fn status_of_spec(spec: &AgentSpec, config: &crate::config::AppConfig) -> AgentIntegrationStatus {
    if matches!(spec.integration, Integration::Manual) {
        return status_of(spec, None, Ok(IntegrationState::NotInstalled), false);
    }
    let Some((dir, source)) = config_dir(spec, config) else {
        return status_of(spec, None, Err("No home directory".to_string()), false);
    };
    let path = target_path(spec, &dir);
    let state = read_state(spec, &path);
    let location = Location {
        dir: dir.display().to_string(),
        path: path.display().to_string(),
        source,
    };
    status_of(spec, Some(location), state, dir.is_dir())
}

fn load_config() -> crate::config::AppConfig {
    crate::config::load_config_file().unwrap_or_default()
}

/// The status of every built-in agent and every validated custom agent.
pub fn all_statuses(custom_agents: &BTreeMap<String, CustomAgent>) -> Vec<AgentIntegrationStatus> {
    let config = load_config();
    specs(custom_agents)
        .iter()
        .map(|spec| status_of_spec(spec, &config))
        .collect()
}

/// The status of the agent stored under `key`, built-in or custom.
pub fn status_by_key(
    key: &str,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<AgentIntegrationStatus> {
    let spec = find_spec(key, custom_agents)?;
    Some(status_of_spec(&spec, &load_config()))
}

/// Installs or removes tTerm's integration for the agent stored under `key`.
pub fn change_by_key(
    key: &str,
    install: bool,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Result<AgentIntegrationStatus, String> {
    let spec = find_spec(key, custom_agents)
        .ok_or_else(|| format!("The agent '{key}' is not a known agent."))?;
    if matches!(spec.integration, Integration::Manual) {
        return Err(format!(
            "The agent '{}' has no automatic integration. Copy its protocol snippet into the agent instead.",
            spec.display_name
        ));
    }
    let config = load_config();
    let (dir, _) = config_dir(&spec, &config).ok_or("No home directory")?;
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
        Integration::Manual => {}
    }
    Ok(status_of_spec(&spec, &config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_has_a_unique_key_and_id() {
        let specs = specs(&BTreeMap::new());
        let keys: Vec<&str> = specs.iter().map(|spec| spec.key.as_str()).collect();
        assert_eq!(keys, ["claudeCode", "codex", "openCode", "pi", "agy"]);
        let ids: Vec<&str> = specs.iter().map(|spec| spec.id.as_str()).collect();
        assert_eq!(ids, ["claude", "codex", "opencode", "pi", "agy"]);
    }

    #[test]
    fn every_agent_is_named_the_way_the_settings_page_names_it() {
        let specs = specs(&BTreeMap::new());
        let names: Vec<&str> = specs
            .iter()
            .map(|spec| spec.display_name.as_str())
            .collect();
        assert_eq!(
            names,
            ["Claude Code", "Codex", "OpenCode", "pi", "Antigravity CLI"]
        );
    }

    #[test]
    fn a_status_exposes_what_the_settings_page_shows() {
        let codex = find_spec("codex", &BTreeMap::new()).unwrap();
        let status = status_of(
            &codex,
            Some(Location {
                dir: "/home/me/.codex".to_string(),
                path: "/home/me/.codex/hooks.json".to_string(),
                source: ConfigSource::Setting,
            }),
            Ok(IntegrationState::Installed),
            true,
        );
        assert_eq!(status.key, "codex");
        assert_eq!(status.id, "codex");
        assert_eq!(status.display_name, "Codex");
        assert_eq!(status.kind, IntegrationKind::Hooks);
        assert_eq!(status.state, IntegrationState::Installed);
        assert!(status.detected);
        assert_eq!(status.config_dir, "/home/me/.codex");
        assert_eq!(status.config_path, "/home/me/.codex/hooks.json");
        assert_eq!(status.config_source, ConfigSource::Setting);
        assert!(status.error.is_none());
    }

    #[test]
    fn plugins_report_to_tterm() {
        for spec in specs(&BTreeMap::new()) {
            if let Integration::Plugin(plugin) = spec.integration {
                assert!(plugin.content.contains(REPORT_MARKER));
            }
        }
    }

    #[test]
    fn manual_agents_offer_their_protocol_snippet_and_cannot_be_installed() {
        let mut custom = BTreeMap::new();
        let agent: CustomAgent = serde_json::from_value(serde_json::json!({
            "id": "manual-agent",
            "displayName": "Manual Agent"
        }))
        .unwrap();
        custom.insert(agent.id.clone(), agent);
        let status = status_by_key("manual-agent", &custom).unwrap();
        assert_eq!(status.kind, IntegrationKind::Manual);
        assert_eq!(status.state, IntegrationState::NotInstalled);
        assert!(!status.detected);
        assert!(status.preview.contains("--agent-report manual-agent"));
        assert!(status.preview.contains("report processing"));
        assert!(change_by_key("manual-agent", true, &custom).is_err());
        assert!(change_by_key("unknown", true, &custom).is_err());
    }

    #[test]
    fn custom_agents_are_listed_with_their_integration_kind() {
        let mut custom = BTreeMap::new();
        let agent: CustomAgent = serde_json::from_value(serde_json::json!({
            "id": "my-agent",
            "displayName": "My Agent",
            "icon": "",
            "color": "#aabbcc",
            "integration": null
        }))
        .unwrap();
        custom.insert("my-agent".to_string(), agent);
        let statuses = all_statuses(&custom);
        let custom_status = statuses
            .iter()
            .find(|status| status.key == "my-agent")
            .unwrap();
        assert!(!custom_status.builtin);
        assert_eq!(custom_status.icon, "bot");
        assert_eq!(custom_status.color, "#aabbcc");
        assert_eq!(custom_status.kind, IntegrationKind::Manual);
        assert!(change_by_key("my-agent", true, &custom).is_err());
    }
}
