//! User-defined AI coding agents, their validation and the settings shape
//! shared by the config file, backups and sync.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agents::integration::REPORT_MARKER;
use crate::workspace::tab_icons::TAB_ICON_IDS;

/// Built-in agent identifiers as they appear in agent reports.
pub const BUILTIN_AGENT_IDS: &[&str] = &["claude", "codex", "opencode", "pi", "agy"];

/// Built-in agent keys as the settings store their config directories.
pub const BUILTIN_AGENT_KEYS: &[&str] = &["claudeCode", "codex", "openCode", "pi", "agy"];

/// The states an agent hook may report to tTerm.
pub const AGENT_REPORT_STATES: &[&str] =
    &["processing", "waiting", "done", "error", "idle", "ended"];

/// The largest number of custom agents a config may hold.
pub const MAX_CUSTOM_AGENTS: usize = 64;

/// The longest display name or resume argument list a custom agent may have.
const MAX_DISPLAY_NAME_CHARS: usize = 64;
const MAX_RESUME_TOKENS: usize = 16;

/// Whether an id belongs to a built-in agent and cannot be used by a custom one.
pub fn is_reserved_agent_id(id: &str) -> bool {
    BUILTIN_AGENT_IDS
        .iter()
        .chain(BUILTIN_AGENT_KEYS.iter())
        .any(|builtin| id.eq_ignore_ascii_case(builtin))
}

/// Whether `id` has the lowercase identifier shape agent reports accept.
pub fn is_valid_agent_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    let Some(first) = bytes.first() else {
        return false;
    };
    bytes.len() <= 32
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// How tTerm groups hook events in an agent's JSON settings file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JsonHookSchema {
    /// `hooks.<Event>` is a list of groups with a `hooks` handler array.
    #[default]
    NestedGroups,
    /// `hooks.<Event>` is a flat list of commands.
    FlatCommands,
}

/// How a hook command reaches the terminal that runs the agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HookTransport {
    /// Print the report where the agent's terminal reads stdout.
    ClaudeTerminalSequence,
    /// Walk the process tree for the process's TTY and write the report there.
    #[default]
    PosixTtyWalk,
    /// Walk the process tree and emit the report as JSON on stdout.
    PosixTtyWalkJsonStdout,
    /// Write directly to the agent's TTY.
    DirectTty,
}

/// One hook event and the state tTerm reports when it fires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookEventMapping {
    /// The agent's hook event name.
    pub event: String,
    /// The state to report: one of [`AGENT_REPORT_STATES`].
    pub state: String,
}

/// How tTerm installs itself into a custom agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CustomAgentIntegration {
    /// Hooks merged into a JSON settings file of the agent.
    #[serde(rename_all = "camelCase")]
    JsonHooks {
        /// Environment variable that moves the config directory.
        #[serde(default)]
        config_dir_env: String,
        /// Path segments added when the directory comes from the variable.
        #[serde(default)]
        under_variable: Vec<String>,
        /// Path segments under the home directory otherwise.
        default_dir: Vec<String>,
        /// Settings file name under the config directory.
        file: String,
        /// How hook groups are laid out in the file.
        #[serde(default)]
        schema: JsonHookSchema,
        /// How the hook command reaches the terminal.
        #[serde(default)]
        transport: HookTransport,
        /// Process name matched while walking the process tree.
        #[serde(default)]
        process_name: String,
        /// Whether generated hook commands include a version field.
        #[serde(default)]
        include_version: bool,
        /// Hook events and the states they report.
        events: Vec<HookEventMapping>,
    },
    /// A file of tTerm's own the agent loads as a plugin.
    #[serde(rename_all = "camelCase")]
    PluginFile {
        /// Environment variable that moves the config directory.
        #[serde(default)]
        config_dir_env: String,
        /// Path segments added when the directory comes from the variable.
        #[serde(default)]
        under_variable: Vec<String>,
        /// Path segments under the home directory otherwise.
        default_dir: Vec<String>,
        /// Path segments of the plugin file under the config directory.
        path: Vec<String>,
        /// The plugin file's contents.
        content: String,
    },
}

/// A user-defined agent tTerm recognizes and can hook into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomAgent {
    /// The agent's lowercase id, which is also its map key.
    pub id: String,
    /// The name shown in settings and tabs.
    pub display_name: String,
    /// A tab icon id, or empty for the default bot icon.
    #[serde(default)]
    pub icon: String,
    /// A `#rrggbb` tint, or empty for the theme foreground.
    #[serde(default)]
    pub color: String,
    /// Executables whose command lines start this agent.
    #[serde(default)]
    pub executables: Vec<String>,
    /// Package names that also identify this agent.
    #[serde(default)]
    pub packages: Vec<String>,
    /// Subcommands that identify a headless run.
    #[serde(default)]
    pub headless_subcommands: Vec<String>,
    /// Flags that identify a headless run.
    #[serde(default)]
    pub headless_flags: Vec<String>,
    /// Flags that take a value, so their argument is not taken as a command.
    #[serde(default)]
    pub value_options: Vec<String>,
    /// Whether the agent reports when it stops.
    #[serde(default)]
    pub reports_stops: bool,
    /// Whether a report's cwd is preferred over the shell's.
    #[serde(default)]
    pub prefer_report_cwd: bool,
    /// Command line to resume a session; one argument must contain `{session}`.
    #[serde(default)]
    pub resume_argv: Vec<String>,
    /// How tTerm hooks into the agent, when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration: Option<CustomAgentIntegration>,
}

/// Normalizes and validates one custom agent, trimming its strings and
/// deduplicating token lists so the stored shape is canonical.
pub fn validate_custom_agent(agent: &CustomAgent) -> Result<CustomAgent, String> {
    let id = agent.id.trim();
    if !is_valid_agent_id(id) {
        return Err(format!(
            "The agent id '{id}' must be 1 to 32 lowercase letters, digits or hyphens and start with a letter or digit."
        ));
    }
    if is_reserved_agent_id(id) {
        return Err(format!(
            "The agent id '{id}' is reserved for a built-in agent."
        ));
    }
    let display_name = agent.display_name.trim();
    if display_name.is_empty() {
        return Err("The agent display name is required.".to_string());
    }
    if display_name.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err(format!(
            "The agent display name cannot be longer than {MAX_DISPLAY_NAME_CHARS} characters."
        ));
    }
    if display_name.chars().any(char::is_control) {
        return Err("The agent display name cannot contain control characters.".to_string());
    }
    let icon = agent.icon.trim();
    if !icon.is_empty() && !TAB_ICON_IDS.contains(&icon) {
        return Err(format!(
            "The agent icon '{icon}' is not an available tab icon."
        ));
    }
    Ok(CustomAgent {
        id: id.to_owned(),
        display_name: display_name.to_owned(),
        icon: icon.to_owned(),
        color: normalize_color(&agent.color)?,
        executables: normalize_token_list("Executables", &agent.executables, true)?,
        packages: normalize_token_list("Packages", &agent.packages, true)?,
        headless_subcommands: normalize_token_list(
            "Headless subcommands",
            &agent.headless_subcommands,
            false,
        )?,
        headless_flags: normalize_token_list("Headless flags", &agent.headless_flags, true)?,
        value_options: normalize_token_list("Value options", &agent.value_options, true)?,
        reports_stops: agent.reports_stops,
        prefer_report_cwd: agent.prefer_report_cwd,
        resume_argv: normalize_resume_argv(&agent.resume_argv)?,
        integration: agent
            .integration
            .as_ref()
            .map(validate_integration)
            .transpose()?,
    })
}

/// Deserializes `custom_agents` tolerantly so one malformed, malicious or
/// future-version entry never fails the whole config or backup load.
pub fn deserialize_custom_agents_map<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, CustomAgent>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(normalize_custom_agents(&value))
}

/// Turns a JSON object of agents into the valid map startup can use, skipping
/// malformed entries instead of failing the whole config load.
pub fn normalize_custom_agents(value: &Value) -> BTreeMap<String, CustomAgent> {
    let mut agents = BTreeMap::new();
    let Some(entries) = value.as_object() else {
        return agents;
    };
    for (key, entry) in entries {
        if agents.len() >= MAX_CUSTOM_AGENTS {
            break;
        }
        let Ok(agent) = serde_json::from_value::<CustomAgent>(entry.clone()) else {
            continue;
        };
        let Ok(agent) = validate_custom_agent(&agent) else {
            continue;
        };
        if key == &agent.id {
            agents.insert(key.clone(), agent);
        }
    }
    agents
}

/// Strictly validates a full custom agent map before saving it.
pub fn validate_custom_agents_map(
    agents: &BTreeMap<String, CustomAgent>,
) -> Result<BTreeMap<String, CustomAgent>, String> {
    if agents.len() > MAX_CUSTOM_AGENTS {
        return Err(format!(
            "At most {MAX_CUSTOM_AGENTS} custom agents can be saved."
        ));
    }
    let mut validated = BTreeMap::new();
    for (key, agent) in agents {
        let normalized = validate_custom_agent(agent)
            .map_err(|error| format!("Custom agent '{key}' is invalid: {error}"))?;
        if key != &normalized.id {
            return Err(format!(
                "The custom agent key '{key}' does not match its id '{}'.",
                normalized.id
            ));
        }
        validated.insert(key.clone(), normalized);
    }
    Ok(validated)
}

/// The lowercased `#rrggbb` color, or empty when no tint was chosen.
fn normalize_color(value: &str) -> Result<String, String> {
    let color = value.trim();
    if color.is_empty() {
        return Ok(String::new());
    }
    let bytes = color.as_bytes();
    if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        return Ok(color.to_ascii_lowercase());
    }
    Err(format!(
        "The agent color '{color}' is not a #rrggbb hex color."
    ))
}

/// Trims and deduplicates a token list, rejecting control characters and,
/// where program tokens are expected, whitespace.
fn normalize_token_list(
    label: &str,
    values: &[String],
    reject_whitespace: bool,
) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    for raw in values {
        let token = raw.trim();
        if token.is_empty() {
            return Err(format!("{label} cannot contain an empty value."));
        }
        if token.chars().any(char::is_control) {
            return Err(format!("{label} cannot contain control characters."));
        }
        if reject_whitespace && token.chars().any(char::is_whitespace) {
            return Err(format!("{label} cannot contain whitespace."));
        }
        if !tokens.iter().any(|existing| existing == token) {
            tokens.push(token.to_owned());
        }
    }
    Ok(tokens)
}

/// Validates the resume command line, which must name a safe executable and
/// pass `{session}` in one of its arguments.
fn normalize_resume_argv(argv: &[String]) -> Result<Vec<String>, String> {
    if argv.is_empty() {
        return Ok(Vec::new());
    }
    if argv.len() > MAX_RESUME_TOKENS {
        return Err(format!(
            "The resume command cannot have more than {MAX_RESUME_TOKENS} arguments."
        ));
    }
    let mut tokens = Vec::with_capacity(argv.len());
    for raw in argv {
        let token = raw.trim();
        if token.is_empty() {
            return Err("The resume command cannot contain an empty argument.".to_string());
        }
        if token.chars().any(char::is_control) {
            return Err("The resume command cannot contain control characters.".to_string());
        }
        tokens.push(token.to_owned());
    }
    let executable = &tokens[0];
    if executable.chars().any(|character| {
        character.is_whitespace()
            || matches!(
                character,
                ';' | '|'
                    | '&'
                    | '<'
                    | '>'
                    | '`'
                    | '$'
                    | '\''
                    | '"'
                    | '*'
                    | '?'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '!'
                    | '#'
                    | '~'
                    | '%'
                    | '^'
            )
    }) {
        return Err(
            "The resume command executable cannot contain whitespace or shell metacharacters."
                .to_string(),
        );
    }
    if !tokens
        .iter()
        .skip(1)
        .any(|argument| argument.contains("{session}"))
    {
        return Err(
            "The resume command must include {session} in one of its arguments.".to_string(),
        );
    }
    Ok(tokens)
}

/// Validates one integration, normalizing every path segment and hook event.
fn validate_integration(
    integration: &CustomAgentIntegration,
) -> Result<CustomAgentIntegration, String> {
    match integration {
        CustomAgentIntegration::JsonHooks {
            config_dir_env,
            under_variable,
            default_dir,
            file,
            schema,
            transport,
            process_name,
            include_version,
            events,
        } => Ok(CustomAgentIntegration::JsonHooks {
            config_dir_env: normalize_config_dir_env(config_dir_env)?,
            under_variable: normalize_dir_segments("Variable subfolders", under_variable, false)?,
            default_dir: normalize_dir_segments("Default folders", default_dir, true)?,
            file: normalize_json_file_name(file)?,
            schema: schema.clone(),
            transport: transport.clone(),
            process_name: normalize_process_name(process_name)?,
            include_version: *include_version,
            events: normalize_events(events)?,
        }),
        CustomAgentIntegration::PluginFile {
            config_dir_env,
            under_variable,
            default_dir,
            path,
            content,
        } => Ok(CustomAgentIntegration::PluginFile {
            config_dir_env: normalize_config_dir_env(config_dir_env)?,
            under_variable: normalize_dir_segments("Variable subfolders", under_variable, false)?,
            default_dir: normalize_dir_segments("Default folders", default_dir, true)?,
            path: normalize_dir_segments("Plugin path", path, true)?,
            content: normalize_plugin_content(content)?,
        }),
    }
}

/// The trimmed environment variable name, or empty when the agent has none.
fn normalize_config_dir_env(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty() {
        return Ok(String::new());
    }
    let bytes = name.as_bytes();
    let first_ok = bytes
        .first()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_');
    let rest_ok = bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_');
    if !first_ok || !rest_ok {
        return Err(format!(
            "The config directory variable '{name}' is not a valid environment variable name."
        ));
    }
    Ok(name.to_owned())
}

/// Checks directory segments that are joined under a config directory, so a
/// custom agent cannot escape it with a separator or `..`.
fn normalize_dir_segments(
    label: &str,
    values: &[String],
    require_non_empty: bool,
) -> Result<Vec<String>, String> {
    if require_non_empty && values.is_empty() {
        return Err(format!("{label} must contain at least one folder name."));
    }
    let mut segments = Vec::with_capacity(values.len());
    for raw in values {
        let segment = raw.trim();
        if segment.is_empty() {
            return Err(format!("{label} cannot contain an empty folder name."));
        }
        if segment.chars().any(char::is_control) {
            return Err(format!("{label} cannot contain control characters."));
        }
        if segment.contains('/') || segment.contains('\\') {
            return Err(format!(
                "{label} cannot contain a path separator; use separate entries."
            ));
        }
        if segment == "." || segment == ".." {
            return Err(format!("{label} cannot contain '.' or '..'."));
        }
        segments.push(segment.to_owned());
    }
    Ok(segments)
}

/// The safe single-file settings name, which must be a `.json` file.
fn normalize_json_file_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.chars().any(char::is_control)
        || !name.ends_with(".json")
    {
        return Err(format!(
            "The hook settings file '{name}' must be a single .json file name."
        ));
    }
    Ok(name.to_owned())
}

/// Trims the process name and rejects characters that would break a quoted
/// shell or process-listing script.
fn normalize_process_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    if name
        .chars()
        .any(|character| character.is_control() || matches!(character, '\'' | '"' | '\\'))
    {
        return Err(
            "The process name cannot contain control characters, quotes or backslashes."
                .to_string(),
        );
    }
    Ok(name.to_owned())
}

/// Validates the `REPORT_MARKER` is present so tTerm only ever installs
/// and uninstalls its own plugin file.
fn normalize_plugin_content(content: &str) -> Result<String, String> {
    if content.trim().is_empty() {
        return Err("The plugin file content is required.".to_string());
    }
    if !content.contains(REPORT_MARKER) {
        return Err(format!(
            "The plugin file content must report through '{REPORT_MARKER}'."
        ));
    }
    Ok(content.to_owned())
}

/// Validates hook events, keeping the first mapping for each event name.
fn normalize_events(events: &[HookEventMapping]) -> Result<Vec<HookEventMapping>, String> {
    if events.is_empty() {
        return Err("JSON hooks must include at least one event.".to_string());
    }
    let mut normalized: Vec<HookEventMapping> = Vec::new();
    for mapping in events {
        let event = mapping.event.trim();
        if event.is_empty() {
            return Err("A hook event name cannot be empty.".to_string());
        }
        if event.chars().any(char::is_control) {
            return Err("A hook event name cannot contain control characters.".to_string());
        }
        let state = mapping.state.trim();
        if !AGENT_REPORT_STATES.contains(&state) {
            return Err(format!(
                "The hook state '{state}' is not one of {}.",
                AGENT_REPORT_STATES.join(", ")
            ));
        }
        if normalized.iter().any(|existing| existing.event == event) {
            continue;
        }
        normalized.push(HookEventMapping {
            event: event.to_owned(),
            state: state.to_owned(),
        });
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests;
