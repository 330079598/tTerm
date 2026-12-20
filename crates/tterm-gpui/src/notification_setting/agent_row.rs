//! One AI agent's integration row: its state, installing, updating or removing
//! it, and what tTerm adds to the agent's config file.
//!
//! The row is reusable: the Notifications page mounts one per agent from
//! [`tterm_core::agent_integration::AGENTS`], and the remote-agent dialog mounts
//! the same rows for the agents that run on an SSH host. Every action goes
//! back through [`AgentRowHost`], so the page or dialog owns the write, the
//! busy state and the error.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Hsla, Role, Stateful, Window, div, px};
use tterm_core::agent_integration::{
    Agent, AgentIntegrationStatus, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::workspace::tab_icons::AGENT_LOGO_COLORS;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{BOT, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::tab_icons::{agent_logo_bytes, parse_hex_color};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;
use tterm_ui::tokens::theme::Theme;

use super::NotificationSetting;

/// The debug selector of one agent's row.
pub(crate) fn agent_row_id(agent: Agent) -> String {
    format!("settings-notifications-agent-{}", agent.key())
}

/// The debug selector of one control inside an agent's row.
pub(crate) fn agent_action_id(agent: Agent, action: &str) -> String {
    format!("settings-notifications-agent-{}-{action}", agent.key())
}

/// Where an agent's hooks are installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentRowPlace {
    /// This computer, whose config directory the user can pick.
    Local,
    /// The SSH host a tab is connected to, whose config directory comes from
    /// the server's environment.
    Remote,
}

/// What an agent row needs from the page or dialog that mounts it.
pub(crate) trait AgentRowHost: Sized + 'static {
    /// The colors the row draws with.
    fn row_theme(&self) -> Theme;
    /// Whether the agent runs here or on a remote host.
    fn row_place(&self) -> AgentRowPlace;
    /// One catalogue label.
    fn row_text(&self, cx: &App, key: TranslationKey) -> String;
    /// One catalogue label with interpolation arguments.
    fn row_text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String;
    /// The description paragraph under a row's heading.
    fn row_field_description(&self, description: String) -> Div;
    /// The agent whose install or removal is in flight.
    fn row_busy_agent(&self) -> Option<&str>;
    /// The agent whose "what is added" panel is open.
    fn row_expanded_agent(&self) -> Option<&str>;
    /// Installs or removes one agent's hooks.
    fn row_change_agent(&mut self, agent: Agent, install: bool, cx: &mut Context<Self>);
    /// Opens or closes one agent's "what is added" panel.
    fn row_toggle_preview(&mut self, agent: Agent, cx: &mut Context<Self>);
    /// Asks for an agent's config directory and saves it.
    fn row_choose_dir(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>);
    /// Drops an agent's chosen config directory.
    fn row_reset_dir(&mut self, agent: Agent, cx: &mut Context<Self>);
}

impl AgentRowHost for NotificationSetting {
    fn row_theme(&self) -> Theme {
        self.theme
    }

    fn row_place(&self) -> AgentRowPlace {
        AgentRowPlace::Local
    }

    fn row_text(&self, cx: &App, key: TranslationKey) -> String {
        self.text(cx, key)
    }

    fn row_text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.text_args(cx, key, arguments)
    }

    fn row_field_description(&self, description: String) -> Div {
        self.field_description(description)
    }

    fn row_busy_agent(&self) -> Option<&str> {
        self.busy_agent()
    }

    fn row_expanded_agent(&self) -> Option<&str> {
        self.expanded_agent()
    }

    fn row_change_agent(&mut self, agent: Agent, install: bool, cx: &mut Context<Self>) {
        self.change_agent(agent, install, cx);
    }

    fn row_toggle_preview(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.toggle_agent_preview(agent, cx);
    }

    fn row_choose_dir(&mut self, agent: Agent, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_agent_dir(agent, window, cx);
    }

    fn row_reset_dir(&mut self, agent: Agent, cx: &mut Context<Self>) {
        self.reset_agent_dir(agent, cx);
    }
}

/// One agent's integration row.
pub(crate) struct AgentIntegrationRow;

impl AgentIntegrationRow {
    /// Renders the row for `status`, reading the host's busy and expanded
    /// state so a click goes through the host's own write.
    pub(crate) fn render<T: AgentRowHost>(
        host: &T,
        status: &AgentIntegrationStatus,
        cx: &mut Context<T>,
    ) -> Stateful<Div> {
        let colors = host.row_theme().colors;
        let agent = status.agent;
        let busy = host.row_busy_agent();
        let agent_busy = busy.is_some_and(|key| key == agent.key());
        // A busy agent or one whose config cannot be read cannot be changed.
        let actions_disabled = busy.is_some() || status.error.is_some();
        let expanded = host.row_expanded_agent() == Some(agent.key());
        let mut row = div()
            .id(agent_row_id(agent))
            .debug_selector({
                let id = agent_row_id(agent);
                move || id.clone()
            })
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(agent_logo(agent, colors))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Self::heading(host, status, cx))
                                    .child(host.row_field_description(describe(host, status, cx))),
                            ),
                    )
                    .child(Self::actions(host, status, actions_disabled, cx)),
            );
        if let Some(note) = note_key(agent, status.state) {
            row = row.child(
                div()
                    .ml(px(24.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(host.row_text(cx, note)),
            );
        }
        row = row.child(Self::links(host, status, agent_busy, expanded, cx));
        if expanded {
            row = row.child(Self::preview(host, status, cx));
        }
        row
    }

    /// The agent's name and the badge of its state.
    fn heading<T: AgentRowHost>(
        host: &T,
        status: &AgentIntegrationStatus,
        cx: &mut Context<T>,
    ) -> Div {
        let colors = host.row_theme().colors;
        let mut heading = div().flex().items_center().gap(px(8.0)).child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(status.agent.display_name()),
        );
        if let Some(key) = state_key(status.state) {
            heading = heading.child(
                div()
                    .rounded(px(4.0))
                    .px(px(6.0))
                    .py(px(1.0))
                    .bg(hsla(colors.muted, 1.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(host.row_text(cx, key)),
            );
        }
        heading
    }

    /// The Install or Update button and the Uninstall button.
    fn actions<T: AgentRowHost>(
        host: &T,
        status: &AgentIntegrationStatus,
        disabled: bool,
        cx: &mut Context<T>,
    ) -> Div {
        let theme = host.row_theme();
        let agent = status.agent;
        let mut actions = div().flex().flex_shrink_0().items_center().gap(px(8.0));
        if status.state != IntegrationState::Installed {
            let label = host.row_text(
                cx,
                if status.state == IntegrationState::Outdated {
                    keys::notifications::AGENTS_UPDATE
                } else {
                    keys::notifications::AGENTS_INSTALL
                },
            );
            let id = agent_action_id(agent, "install");
            actions = actions.child(
                button(
                    id.clone(),
                    label,
                    Variant::Default,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || id.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.row_change_agent(agent, true, cx);
                }))
                .test_support(),
            );
        }
        if status.state != IntegrationState::NotInstalled {
            let label = host.row_text(cx, keys::notifications::AGENTS_UNINSTALL);
            let id = agent_action_id(agent, "uninstall");
            actions = actions.child(
                button(
                    id.clone(),
                    label,
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || id.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.row_change_agent(agent, false, cx);
                }))
                .test_support(),
            );
        }
        actions
    }

    /// What tTerm adds to the agent's file, shown once the row is expanded.
    fn preview<T: AgentRowHost>(
        host: &T,
        status: &AgentIntegrationStatus,
        cx: &mut Context<T>,
    ) -> Div {
        let colors = host.row_theme().colors;
        let id = agent_action_id(status.agent, "preview");
        let scroll_id = format!("{id}-scroll");
        div()
            .ml(px(24.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(changes_description(host, status, cx)),
            )
            .child(
                ScrollContainer::with_vertical_scrollbar(
                    scroll_id,
                    div()
                        .id(id.clone())
                        .debug_selector(move || id.clone())
                        .max_h(px(240.0))
                        .rounded(px(6.0))
                        .bg(hsla(colors.muted, 1.0))
                        .p(px(12.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(status.preview.clone()),
                )
                .stop_scroll_propagation(),
            )
    }

    /// The config-source label and the folder links, with the preview toggle.
    fn links<T: AgentRowHost>(
        host: &T,
        status: &AgentIntegrationStatus,
        busy: bool,
        expanded: bool,
        cx: &mut Context<T>,
    ) -> impl IntoElement {
        let colors = host.row_theme().colors;
        let agent = status.agent;
        let mut links = div()
            .ml(px(24.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0));
        // A remote agent's directory comes from the server's environment, so
        // the page's folder picker has nothing to offer there.
        if host.row_place() == AgentRowPlace::Local {
            let source = host.row_text(cx, source_key(status.config_source));
            let choose = host.row_text(cx, keys::notifications::AGENTS_CHOOSE_CONFIG_DIR);
            links = links.child(source).child(link(
                host,
                agent_action_id(agent, "choose"),
                choose,
                busy,
                move |this, window, cx| this.row_choose_dir(agent, window, cx),
                cx,
            ));
            if status.config_source == ConfigSource::Setting {
                let reset = host.row_text(cx, keys::notifications::AGENTS_RESET_CONFIG_DIR);
                links = links.child(link(
                    host,
                    agent_action_id(agent, "reset"),
                    reset,
                    busy,
                    move |this, _, cx| this.row_reset_dir(agent, cx),
                    cx,
                ));
            }
        }
        let toggle = host.row_text(
            cx,
            if expanded {
                keys::notifications::AGENTS_HIDE_CHANGES
            } else {
                keys::notifications::AGENTS_SHOW_CHANGES
            },
        );
        links.child(link(
            host,
            agent_action_id(agent, "changes"),
            toggle,
            false,
            move |this, _, cx| this.row_toggle_preview(agent, cx),
            cx,
        ))
    }
}

/// An underlined link that runs one host action.
fn link<T: AgentRowHost>(
    host: &T,
    id: String,
    label: String,
    disabled: bool,
    action: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let colors = host.row_theme().colors;
    let selector = id.clone();
    let aria = label.clone();
    let element = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria)
        .opacity(if disabled { 0.5 } else { 1.0 })
        .text_color(hsla(colors.foreground, 1.0))
        .child(label);
    if disabled {
        return element.test_support();
    }
    element
        .cursor_pointer()
        .hover(|style| style.text_color(hsla(colors.foreground, 1.0)))
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
        .test_support()
}

/// The edge length of an agent's logo, matching the glyphs beside it.
const LOGO_SIZE: f32 = 16.0;

/// The shared logo id of one agent, which is the name its reports give.
pub(super) fn agent_logo_id(agent: Agent) -> &'static str {
    match agent {
        Agent::ClaudeCode => "claude",
        Agent::Codex => "codex",
        Agent::OpenCode => "opencode",
        Agent::Pi => "pi",
    }
}

/// The color an agent's logo is drawn in: its own when the shared table gives
/// it one, and the theme's foreground otherwise.
pub(super) fn agent_logo_tint(agent: Agent, foreground: Hsla) -> Hsla {
    let id = agent_logo_id(agent);
    AGENT_LOGO_COLORS
        .iter()
        .find_map(|(agent_id, color)| (*agent_id == id).then_some(*color))
        .and_then(parse_hex_color)
        .unwrap_or(foreground)
}

/// An agent's shared logo at 16 px, or the bot glyph if its bytes are missing.
fn agent_logo(agent: Agent, colors: Colors) -> Div {
    div().flex_shrink_0().mt(px(1.0)).child(icon(
        agent_logo_bytes(agent_logo_id(agent)).unwrap_or(BOT),
        agent_logo_tint(agent, hsla(colors.foreground, 1.0)),
        LOGO_SIZE,
    ))
}

/// The badge key of a state, or `None` for an agent without hooks.
fn state_key(state: IntegrationState) -> Option<TranslationKey> {
    match state {
        IntegrationState::Installed => Some(keys::notifications::AGENTS_STATES_INSTALLED),
        IntegrationState::Outdated => Some(keys::notifications::AGENTS_STATES_OUTDATED),
        IntegrationState::NotInstalled => None,
    }
}

/// The catalogue key that names where the agent's config directory came from.
fn source_key(source: ConfigSource) -> TranslationKey {
    match source {
        ConfigSource::Setting => keys::notifications::AGENTS_CONFIG_SOURCES_SETTING,
        ConfigSource::Environment => keys::notifications::AGENTS_CONFIG_SOURCES_ENVIRONMENT,
        ConfigSource::Default => keys::notifications::AGENTS_CONFIG_SOURCES_DEFAULT,
    }
}

/// The note the reference page adds for an agent whose hooks have caveats.
fn note_key(agent: Agent, state: IntegrationState) -> Option<TranslationKey> {
    if state == IntegrationState::NotInstalled {
        return None;
    }
    match agent {
        Agent::Codex => Some(keys::notifications::AGENTS_NOTES_CODEX),
        Agent::OpenCode => Some(keys::notifications::AGENTS_NOTES_OPEN_CODE),
        Agent::ClaudeCode | Agent::Pi => None,
    }
}

/// What the page says one agent's integration is doing.
fn describe<T: AgentRowHost>(
    host: &T,
    status: &AgentIntegrationStatus,
    cx: &mut Context<T>,
) -> String {
    let name = status.agent.display_name();
    let path = status.config_path.as_str();
    if let Some(error) = status.error.as_deref() {
        return host.row_text_args(
            cx,
            keys::notifications::AGENTS_READ_FAILED,
            &[("error", ArgumentValue::Text(error))],
        );
    }
    let arguments = [
        ("agent", ArgumentValue::Text(name)),
        ("path", ArgumentValue::Text(path)),
    ];
    match status.state {
        IntegrationState::Installed => {
            host.row_text_args(cx, keys::notifications::AGENTS_INSTALLED_DESC, &arguments)
        }
        IntegrationState::Outdated => {
            host.row_text_args(cx, keys::notifications::AGENTS_OUTDATED_DESC, &arguments)
        }
        IntegrationState::NotInstalled => {
            if !status.detected {
                host.row_text_args(
                    cx,
                    keys::notifications::AGENTS_NOT_DETECTED_DESC,
                    &arguments,
                )
            } else if status.kind == IntegrationKind::Plugin {
                host.row_text_args(
                    cx,
                    keys::notifications::AGENTS_NOT_INSTALLED_PLUGIN_DESC,
                    &arguments,
                )
            } else {
                host.row_text_args(
                    cx,
                    keys::notifications::AGENTS_NOT_INSTALLED_DESC,
                    &arguments,
                )
            }
        }
    }
}

/// What the expanded panel says tTerm adds to the agent's file.
fn changes_description<T: AgentRowHost>(
    host: &T,
    status: &AgentIntegrationStatus,
    cx: &mut Context<T>,
) -> String {
    let key = if status.kind == IntegrationKind::Plugin {
        keys::notifications::AGENTS_CHANGES_PLUGIN_DESC
    } else {
        keys::notifications::AGENTS_CHANGES_DESC
    };
    host.row_text_args(
        cx,
        key,
        &[("path", ArgumentValue::Text(status.config_path.as_str()))],
    )
}
