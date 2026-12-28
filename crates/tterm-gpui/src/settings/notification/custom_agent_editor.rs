//! The inline custom-agent editor's state: its inputs, the integration mode
//! and the parsing that turns the draft into a validated [`CustomAgent`].
//!
//! The editor keeps every input entity alive while it is open, so switching
//! the integration mode never drops what the user already typed. Editing an
//! existing agent preserves the fields the form does not show, such as its
//! package names and hook transport details.

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{App, AppContext as _, Context, Entity, Window};
use tterm_core::agents::custom::{
    CustomAgent, CustomAgentIntegration, HookEventMapping, HookTransport, JsonHookSchema,
    validate_custom_agent,
};
use tterm_ui::components::color_swatches::ColorSwatches;

/// The debug selector of the "Add custom agent" button.
pub(crate) const CUSTOM_AGENT_ADD_ID: &str = "settings-notifications-custom-agent-add";
/// The debug selector of the inline editor card.
pub(crate) const CUSTOM_AGENT_EDITOR_ID: &str = "settings-notifications-custom-agent-editor";
/// The debug selector of the editor's Save button.
pub(crate) const CUSTOM_AGENT_SAVE_ID: &str = "settings-notifications-custom-agent-save";
/// The debug selector of the editor's Cancel button.
pub(crate) const CUSTOM_AGENT_CANCEL_ID: &str = "settings-notifications-custom-agent-cancel";
/// The debug selector of the editor's inline error banner.
pub(crate) const CUSTOM_AGENT_ERROR_ID: &str = "settings-notifications-custom-agent-error";
/// The debug selector of the editor's ID input.
pub(crate) const CUSTOM_AGENT_ID_INPUT_ID: &str = "settings-notifications-custom-agent-id-input";
/// The debug selector of the read-only ID badge shown while editing.
pub(crate) const CUSTOM_AGENT_ID_BADGE_ID: &str = "settings-notifications-custom-agent-id-badge";
/// The debug selector of the editor's display-name input.
pub(crate) const CUSTOM_AGENT_NAME_INPUT_ID: &str =
    "settings-notifications-custom-agent-name-input";
/// The debug selector of the editor's executables input.
pub(crate) const CUSTOM_AGENT_EXECUTABLES_INPUT_ID: &str =
    "settings-notifications-custom-agent-executables-input";
/// The debug selector of the editor's resume input.
pub(crate) const CUSTOM_AGENT_RESUME_INPUT_ID: &str =
    "settings-notifications-custom-agent-resume-input";
/// The debug selector of the editor's config-directory environment input.
pub(crate) const CUSTOM_AGENT_ENV_INPUT_ID: &str = "settings-notifications-custom-agent-env-input";
/// The debug selector of the editor's default-directory input.
pub(crate) const CUSTOM_AGENT_DIR_INPUT_ID: &str = "settings-notifications-custom-agent-dir-input";
/// The debug selector of the editor's settings-file input.
pub(crate) const CUSTOM_AGENT_FILE_INPUT_ID: &str =
    "settings-notifications-custom-agent-file-input";
/// The debug selector of the editor's hook-events input.
pub(crate) const CUSTOM_AGENT_EVENTS_INPUT_ID: &str =
    "settings-notifications-custom-agent-events-input";
/// The debug selector of the editor's plugin-path input.
pub(crate) const CUSTOM_AGENT_PLUGIN_PATH_INPUT_ID: &str =
    "settings-notifications-custom-agent-plugin-path-input";
/// The debug selector of the editor's plugin-content input.
pub(crate) const CUSTOM_AGENT_PLUGIN_CONTENT_INPUT_ID: &str =
    "settings-notifications-custom-agent-plugin-content-input";
/// The debug selector of the reports-stops switch.
pub(crate) const CUSTOM_AGENT_REPORTS_STOPS_ID: &str =
    "settings-notifications-custom-agent-reports-stops";

/// The mode button selectors.
pub(crate) const CUSTOM_AGENT_MODE_MANUAL_ID: &str =
    "settings-notifications-custom-agent-mode-manual";
pub(crate) const CUSTOM_AGENT_MODE_HOOKS_ID: &str =
    "settings-notifications-custom-agent-mode-hooks";
pub(crate) const CUSTOM_AGENT_MODE_PLUGIN_ID: &str =
    "settings-notifications-custom-agent-mode-plugin";

/// The hook-schema button selectors.
pub(crate) const CUSTOM_AGENT_SCHEMA_NESTED_ID: &str =
    "settings-notifications-custom-agent-schema-nested";
pub(crate) const CUSTOM_AGENT_SCHEMA_FLAT_ID: &str =
    "settings-notifications-custom-agent-schema-flat";

/// The transport button selectors.
pub(crate) const CUSTOM_AGENT_TRANSPORT_TTY_ID: &str =
    "settings-notifications-custom-agent-transport-tty";
pub(crate) const CUSTOM_AGENT_TRANSPORT_TTY_JSON_ID: &str =
    "settings-notifications-custom-agent-transport-tty-json";
pub(crate) const CUSTOM_AGENT_TRANSPORT_CLAUDE_ID: &str =
    "settings-notifications-custom-agent-transport-claude";
pub(crate) const CUSTOM_AGENT_TRANSPORT_DIRECT_ID: &str =
    "settings-notifications-custom-agent-transport-direct";

/// The icon choices the editor offers.
pub(crate) const CUSTOM_AGENT_ICONS: [&str; 10] = [
    "bot", "sparkles", "code", "terminal", "cpu", "zap", "rocket", "wrench", "flame", "layers",
];

/// The debug selector prefix of an icon choice.
pub(crate) const CUSTOM_AGENT_ICON_PREFIX: &str = "settings-notifications-custom-agent-icon-";
/// The id of the color row, which prefixes each of its swatches.
pub(crate) const CUSTOM_AGENT_COLOR_ID: &str = "settings-notifications-custom-agent-color";

/// The selector of one integration-mode button.
pub(crate) fn custom_agent_mode_id(mode: CustomAgentMode) -> &'static str {
    match mode {
        CustomAgentMode::Manual => CUSTOM_AGENT_MODE_MANUAL_ID,
        CustomAgentMode::JsonHooks => CUSTOM_AGENT_MODE_HOOKS_ID,
        CustomAgentMode::PluginFile => CUSTOM_AGENT_MODE_PLUGIN_ID,
    }
}

/// The selector of one icon choice.
pub(crate) fn custom_agent_icon_id(icon: &str) -> String {
    format!("{CUSTOM_AGENT_ICON_PREFIX}{icon}")
}

/// The selector of one hook-schema button.
pub(crate) fn custom_agent_schema_id(schema: &JsonHookSchema) -> &'static str {
    match schema {
        JsonHookSchema::NestedGroups => CUSTOM_AGENT_SCHEMA_NESTED_ID,
        JsonHookSchema::FlatCommands => CUSTOM_AGENT_SCHEMA_FLAT_ID,
    }
}

/// The selector of one transport button.
pub(crate) fn custom_agent_transport_id(transport: &HookTransport) -> &'static str {
    match transport {
        HookTransport::PosixTtyWalk => CUSTOM_AGENT_TRANSPORT_TTY_ID,
        HookTransport::PosixTtyWalkJsonStdout => CUSTOM_AGENT_TRANSPORT_TTY_JSON_ID,
        HookTransport::ClaudeTerminalSequence => CUSTOM_AGENT_TRANSPORT_CLAUDE_ID,
        HookTransport::DirectTty => CUSTOM_AGENT_TRANSPORT_DIRECT_ID,
    }
}

/// How the editor installs itself into the agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CustomAgentMode {
    /// No files; the agent reports through the documented protocol.
    #[default]
    Manual,
    /// Hooks merged into a JSON settings file.
    JsonHooks,
    /// A plugin file tTerm owns.
    PluginFile,
}

/// The draft of one custom agent being added or edited.
pub(crate) struct CustomAgentEditorState {
    /// The saved key when editing, or `None` while adding a new agent.
    pub(crate) editing_key: Option<String>,
    pub(crate) mode: CustomAgentMode,
    pub(crate) icon: String,
    /// The color swatches, which hold the chosen color themselves.
    pub(crate) color_row: Entity<ColorSwatches>,
    pub(crate) reports_stops: bool,
    pub(crate) schema: JsonHookSchema,
    pub(crate) transport: HookTransport,
    pub(crate) error: Option<String>,
    pub(crate) id_input: Entity<InputState>,
    pub(crate) name_input: Entity<InputState>,
    pub(crate) executables_input: Entity<InputState>,
    pub(crate) resume_input: Entity<InputState>,
    pub(crate) env_input: Entity<InputState>,
    pub(crate) dir_input: Entity<InputState>,
    pub(crate) file_input: Entity<InputState>,
    pub(crate) events_input: Entity<InputState>,
    pub(crate) plugin_path_input: Entity<InputState>,
    pub(crate) plugin_content_input: Entity<TextareaState>,
    /// The agent being edited, so fields the form hides survive a save.
    original: Option<CustomAgent>,
}

/// The values one editor starts with before its inputs are built.
struct SeedValues {
    id: String,
    name: String,
    icon: String,
    executables: String,
    resume: String,
    env: String,
    dir: String,
    file: String,
    events: String,
    plugin_path: String,
    plugin_content: String,
    reports_stops: bool,
    schema: JsonHookSchema,
    transport: HookTransport,
    mode: CustomAgentMode,
}

impl SeedValues {
    fn blank() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            icon: "bot".to_string(),
            executables: String::new(),
            resume: String::new(),
            env: String::new(),
            dir: String::new(),
            file: String::new(),
            events: String::new(),
            plugin_path: String::new(),
            plugin_content: String::new(),
            reports_stops: false,
            schema: JsonHookSchema::default(),
            transport: HookTransport::default(),
            mode: CustomAgentMode::Manual,
        }
    }

    fn from_agent(agent: &CustomAgent) -> Self {
        let mut seed = Self::blank();
        seed.id = agent.id.clone();
        seed.name = agent.display_name.clone();
        if !agent.icon.trim().is_empty() {
            seed.icon = agent.icon.clone();
        }
        seed.executables = agent.executables.join(", ");
        seed.resume = format_resume_argv(&agent.resume_argv);
        seed.reports_stops = agent.reports_stops;
        match &agent.integration {
            Some(CustomAgentIntegration::JsonHooks {
                config_dir_env,
                default_dir,
                file,
                schema,
                transport,
                events,
                ..
            }) => {
                seed.mode = CustomAgentMode::JsonHooks;
                seed.env = config_dir_env.clone();
                seed.dir = default_dir.join("/");
                seed.file = file.clone();
                seed.schema = schema.clone();
                seed.transport = transport.clone();
                seed.events = events
                    .iter()
                    .map(|mapping| format!("{}={}", mapping.event, mapping.state))
                    .collect::<Vec<_>>()
                    .join(", ");
            }
            Some(CustomAgentIntegration::PluginFile {
                config_dir_env,
                default_dir,
                path,
                content,
                ..
            }) => {
                seed.mode = CustomAgentMode::PluginFile;
                seed.env = config_dir_env.clone();
                seed.dir = default_dir.join("/");
                seed.plugin_path = path.join("/");
                seed.plugin_content = content.clone();
            }
            None => {}
        }
        seed
    }
}

impl CustomAgentEditorState {
    /// Creates a blank draft in the default manual mode.
    pub(crate) fn new_blank<O: 'static>(
        color_row: Entity<ColorSwatches>,
        window: &mut Window,
        cx: &mut Context<O>,
    ) -> Self {
        Self::with_seed(SeedValues::blank(), None, color_row, window, cx)
    }

    /// Creates a draft loaded from `agent`, keeping its key as the edit target.
    /// `color_row` already shows the agent's color.
    pub(crate) fn from_agent<O: 'static>(
        agent: &CustomAgent,
        color_row: Entity<ColorSwatches>,
        window: &mut Window,
        cx: &mut Context<O>,
    ) -> Self {
        Self::with_seed(
            SeedValues::from_agent(agent),
            Some(agent.clone()),
            color_row,
            window,
            cx,
        )
    }

    fn with_seed<O: 'static>(
        seed: SeedValues,
        original: Option<CustomAgent>,
        color_row: Entity<ColorSwatches>,
        window: &mut Window,
        cx: &mut Context<O>,
    ) -> Self {
        Self {
            editing_key: original.as_ref().map(|agent| agent.id.clone()),
            mode: seed.mode,
            icon: seed.icon,
            color_row,
            reports_stops: seed.reports_stops,
            schema: seed.schema,
            transport: seed.transport,
            error: None,
            id_input: input_with_value(&seed.id, window, cx),
            name_input: input_with_value(&seed.name, window, cx),
            executables_input: input_with_value(&seed.executables, window, cx),
            resume_input: input_with_value(&seed.resume, window, cx),
            env_input: input_with_value(&seed.env, window, cx),
            dir_input: input_with_value(&seed.dir, window, cx),
            file_input: input_with_value(&seed.file, window, cx),
            events_input: input_with_value(&seed.events, window, cx),
            plugin_path_input: input_with_value(&seed.plugin_path, window, cx),
            plugin_content_input: textarea_with_value(&seed.plugin_content, window, cx),
            original,
        }
    }

    /// The chosen color as `#rrggbb`, or `""` for none.
    pub(crate) fn color(&self, cx: &App) -> String {
        self.color_row.read(cx).value().trim().to_string()
    }

    /// Builds and validates the agent the draft describes.
    pub(crate) fn build_custom_agent(&self, cx: &App) -> Result<CustomAgent, String> {
        let id = match &self.editing_key {
            Some(key) => key.trim().to_string(),
            None => self.id_input.read(cx).value().trim().to_string(),
        };
        let env = self.env_input.read(cx).value().trim().to_string();
        let default_dir = split_segments(self.dir_input.read(cx).value().as_ref());
        let integration = match self.mode {
            CustomAgentMode::Manual => None,
            CustomAgentMode::JsonHooks => {
                Some(self.json_hooks_integration(env, default_dir, cx)?)
            }
            CustomAgentMode::PluginFile => Some(CustomAgentIntegration::PluginFile {
                config_dir_env: env,
                under_variable: self.original_under_variable(),
                default_dir,
                path: split_segments(self.plugin_path_input.read(cx).value().as_ref()),
                content: self.plugin_content_input.read(cx).value().to_string(),
            }),
        };
        let original = self.original.as_ref();
        let agent = CustomAgent {
            id,
            display_name: self.name_input.read(cx).value().to_string(),
            icon: self.icon.trim().to_string(),
            color: self.color(cx),
            executables: split_commas(self.executables_input.read(cx).value().as_ref()),
            packages: original.map_or_else(Vec::new, |agent| agent.packages.clone()),
            headless_subcommands: original
                .map_or_else(Vec::new, |agent| agent.headless_subcommands.clone()),
            headless_flags: original.map_or_else(Vec::new, |agent| agent.headless_flags.clone()),
            value_options: original.map_or_else(Vec::new, |agent| agent.value_options.clone()),
            reports_stops: self.reports_stops,
            prefer_report_cwd: original.is_some_and(|agent| agent.prefer_report_cwd),
            resume_argv: parse_resume_argv(self.resume_input.read(cx).value().as_ref()),
            integration,
        };
        validate_custom_agent(&agent)
    }

    fn json_hooks_integration(
        &self,
        config_dir_env: String,
        default_dir: Vec<String>,
        cx: &App,
    ) -> Result<CustomAgentIntegration, String> {
        let (process_name, include_version) = match self
            .original
            .as_ref()
            .and_then(|agent| agent.integration.as_ref())
        {
            Some(CustomAgentIntegration::JsonHooks {
                process_name,
                include_version,
                ..
            }) => (process_name.clone(), *include_version),
            _ => (String::new(), false),
        };
        Ok(CustomAgentIntegration::JsonHooks {
            config_dir_env,
            under_variable: self.original_under_variable(),
            default_dir,
            file: self.file_input.read(cx).value().to_string(),
            schema: self.schema.clone(),
            transport: self.transport.clone(),
            process_name,
            include_version,
            events: parse_events(self.events_input.read(cx).value().as_ref())?,
        })
    }

    fn original_under_variable(&self) -> Vec<String> {
        match self
            .original
            .as_ref()
            .and_then(|agent| agent.integration.as_ref())
        {
            Some(CustomAgentIntegration::JsonHooks { under_variable, .. })
            | Some(CustomAgentIntegration::PluginFile { under_variable, .. }) => {
                under_variable.clone()
            }
            None => Vec::new(),
        }
    }
}

fn input_with_value<O: 'static>(
    value: &str,
    window: &mut Window,
    cx: &mut Context<O>,
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx));
    if !value.is_empty() {
        input.update(cx, |state, cx| state.set_value(value, window, cx));
    }
    input
}

fn textarea_with_value<O: 'static>(
    value: &str,
    window: &mut Window,
    cx: &mut Context<O>,
) -> Entity<TextareaState> {
    let input = cx.new(|cx| TextareaState::new(window, cx));
    if !value.is_empty() {
        input.update(cx, |state, cx| state.set_value(value, window, cx));
    }
    input
}

fn format_resume_argv(argv: &[String]) -> String {
    argv.iter()
        .map(|token| {
            if token.is_empty()
                || token.chars().any(|character| {
                    character.is_whitespace() || matches!(character, '"' | '\'' | '\\')
                })
            {
                let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
                format!("\"{escaped}\"")
            } else {
                token.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_resume_argv(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(character) = chars.next() {
        match quote {
            Some(active) if character == active => quote = None,
            Some('"') if character == '\\' => {
                if let Some(&next) = chars.peek()
                    && matches!(next, '"' | '\\')
                {
                    current.push(next);
                    chars.next();
                } else {
                    current.push(character);
                }
            }
            Some(_) => current.push(character),
            None if matches!(character, '"' | '\'') => {
                quote = Some(character);
                has_token = true;
            }
            None if character.is_whitespace() => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            None => {
                current.push(character);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(current);
    }
    tokens
}

fn split_commas(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn split_segments(raw: &str) -> Vec<String> {
    raw.split([',', '/', '\\'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_events(raw: &str) -> Result<Vec<HookEventMapping>, String> {
    let mut events = Vec::new();
    for token in raw
        .split(',')
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        let Some((event, state)) = token.split_once('=') else {
            return Err(format!(
                "The hook event '{token}' must be written as Event=state."
            ));
        };
        events.push(HookEventMapping {
            event: event.trim().to_string(),
            state: state.trim().to_string(),
        });
    }
    Ok(events)
}
