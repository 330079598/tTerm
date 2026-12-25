//! One AI agent's integration row: its state, installing, updating or removing
//! it, and what tTerm adds to the agent's config file.
//!
//! The row is reusable: the Notifications page mounts one per built-in and
//! custom agent from the core registry, and the remote-agent dialog mounts
//! the same rows for the agents that run on an SSH host. Every action goes
//! back through [`AgentRowHost`], so the page or dialog owns the write, the
//! busy state and the error.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::agents::integration::{
    AgentIntegrationStatus, AgentNote, ConfigSource, IntegrationKind, IntegrationState,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::NotificationSetting;

/// The debug selector of one agent's row.
pub(crate) fn agent_row_id(key: &str) -> String {
    format!("settings-notifications-agent-{key}")
}

/// The debug selector of one control inside an agent's row.
pub(crate) fn agent_action_id(key: &str, action: &str) -> String {
    format!("settings-notifications-agent-{key}-{action}")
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
    /// The agent key whose install or removal is in flight.
    fn row_busy_agent(&self) -> Option<&str>;
    /// The agent key whose "what is added" panel is open.
    fn row_expanded_agent(&self) -> Option<&str>;
    /// The agent key whose protocol snippet was just copied.
    fn row_copied_agent(&self) -> Option<&str> {
        None
    }
    /// Installs or removes one agent's hooks.
    fn row_change_agent(&mut self, key: &str, install: bool, cx: &mut Context<Self>);
    /// Opens or closes one agent's "what is added" panel.
    fn row_toggle_preview(&mut self, key: &str, cx: &mut Context<Self>);
    /// Copies one agent's protocol snippet and marks it as copied.
    fn row_copy_preview(&mut self, _key: &str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    }
    /// Asks for an agent's config directory and saves it.
    fn row_choose_dir(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>);
    /// Drops an agent's chosen config directory.
    fn row_reset_dir(&mut self, key: &str, cx: &mut Context<Self>);
    /// Opens the inline editor for a custom agent.
    fn row_edit_custom_agent(&mut self, _key: &str, _window: &mut Window, _cx: &mut Context<Self>) {
    }
    /// Deletes a custom agent.
    fn row_delete_custom_agent(&mut self, _key: &str, _cx: &mut Context<Self>) {}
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

    fn row_copied_agent(&self) -> Option<&str> {
        self.copied_agent()
    }

    fn row_change_agent(&mut self, key: &str, install: bool, cx: &mut Context<Self>) {
        self.change_agent(key.to_string(), install, cx);
    }

    fn row_toggle_preview(&mut self, key: &str, cx: &mut Context<Self>) {
        self.toggle_agent_preview(key.to_string(), cx);
    }

    fn row_copy_preview(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        self.copy_agent_preview(key.to_string(), text, cx);
    }

    fn row_choose_dir(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_agent_dir(key.to_string(), window, cx);
    }

    fn row_reset_dir(&mut self, key: &str, cx: &mut Context<Self>) {
        self.reset_agent_dir(key.to_string(), cx);
    }

    fn row_edit_custom_agent(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_edit_custom_agent(key, window, cx);
    }

    fn row_delete_custom_agent(&mut self, key: &str, cx: &mut Context<Self>) {
        self.delete_custom_agent(key, cx);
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
        let key = status.key.as_str();
        let busy = host.row_busy_agent();
        let agent_busy = busy.is_some_and(|busy_key| busy_key == key);
        // A busy agent or one whose config cannot be read cannot be changed.
        let actions_disabled = busy.is_some() || status.error.is_some();
        let expanded = host.row_expanded_agent() == Some(key);
        let mut row = div()
            .id(agent_row_id(key))
            .debug_selector({
                let id = agent_row_id(key);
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
                            .child(agent_icon(status, colors))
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
        if let Some(note) = note_key(status) {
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

    /// The agent's name and the badges of its state and origin.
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
                .child(status.display_name.clone()),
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
        if !status.builtin {
            let id = format!("{}-custom-badge", agent_row_id(&status.key));
            heading = heading.child(
                div()
                    .debug_selector(move || id.clone())
                    .rounded(px(4.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .px(px(6.0))
                    .py(px(1.0))
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(host.row_text(cx, keys::notifications::AGENTS_CUSTOM_BADGE)),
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
        if status.kind == IntegrationKind::Manual {
            return div().flex().flex_shrink_0();
        }
        let key = status.key.as_str();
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
            let id = agent_action_id(key, "install");
            let click_key = status.key.clone();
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
                    this.row_change_agent(&click_key, true, cx);
                }))
                .test_support(),
            );
        }
        if status.state != IntegrationState::NotInstalled {
            let label = host.row_text(cx, keys::notifications::AGENTS_UNINSTALL);
            let id = agent_action_id(key, "uninstall");
            let click_key = status.key.clone();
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
                    this.row_change_agent(&click_key, false, cx);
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
        let id = agent_action_id(&status.key, "preview");
        let scroll_id = format!("{id}-scroll");
        let mut panel = div()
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
            );
        if status.kind == IntegrationKind::Manual {
            let copied = host.row_copied_agent() == Some(status.key.as_str());
            let label = host.row_text(
                cx,
                if copied {
                    keys::notifications::AGENTS_COPIED_SNIPPET
                } else {
                    keys::notifications::AGENTS_COPY_SNIPPET
                },
            );
            let copy_id = agent_action_id(&status.key, "copy");
            let click_key = status.key.clone();
            let snippet = status.preview.clone();
            panel = panel.child(
                button(
                    copy_id.clone(),
                    label,
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    host.row_theme(),
                )
                .debug_selector(move || copy_id.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.row_copy_preview(&click_key, snippet.clone(), cx);
                }))
                .test_support(),
            );
        }
        panel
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
        let key = status.key.as_str();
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
        // the page's folder picker has nothing to offer there. Manual agents
        // have no config directory at all.
        if host.row_place() == AgentRowPlace::Local && status.kind != IntegrationKind::Manual {
            let source = host.row_text(cx, source_key(status.config_source));
            let choose = host.row_text(cx, keys::notifications::AGENTS_CHOOSE_CONFIG_DIR);
            let choose_key = status.key.clone();
            links = links.child(source).child(link(
                host,
                agent_action_id(key, "choose"),
                choose,
                busy,
                move |this, window, cx| this.row_choose_dir(&choose_key, window, cx),
                cx,
            ));
            if status.config_source == ConfigSource::Setting {
                let reset = host.row_text(cx, keys::notifications::AGENTS_RESET_CONFIG_DIR);
                let reset_key = status.key.clone();
                links = links.child(link(
                    host,
                    agent_action_id(key, "reset"),
                    reset,
                    busy,
                    move |this, _, cx| this.row_reset_dir(&reset_key, cx),
                    cx,
                ));
            }
        }
        // Custom agents can be edited and deleted from their local row.
        if host.row_place() == AgentRowPlace::Local && !status.builtin {
            let edit = host.row_text(cx, keys::notifications::AGENTS_CUSTOM_EDIT);
            let edit_key = status.key.clone();
            links = links.child(link(
                host,
                agent_action_id(key, "edit"),
                edit,
                busy,
                move |this, window, cx| {
                    this.row_edit_custom_agent(&edit_key, window, cx);
                },
                cx,
            ));
            let delete = host.row_text(cx, keys::notifications::AGENTS_CUSTOM_DELETE);
            let delete_key = status.key.clone();
            links = links.child(link(
                host,
                agent_action_id(key, "delete"),
                delete,
                busy,
                move |this, _, cx| this.row_delete_custom_agent(&delete_key, cx),
                cx,
            ));
        }
        let manual = status.kind == IntegrationKind::Manual;
        let toggle = host.row_text(
            cx,
            match (manual, expanded) {
                (true, true) => keys::notifications::AGENTS_HIDE_PROTOCOL,
                (true, false) => keys::notifications::AGENTS_SHOW_PROTOCOL,
                (false, true) => keys::notifications::AGENTS_HIDE_CHANGES,
                (false, false) => keys::notifications::AGENTS_SHOW_CHANGES,
            },
        );
        let toggle_key = status.key.clone();
        links.child(link(
            host,
            agent_action_id(key, "changes"),
            toggle,
            false,
            move |this, _, cx| this.row_toggle_preview(&toggle_key, cx),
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

/// The edge length of an agent's icon, matching the glyphs beside it.
const LOGO_SIZE: f32 = 16.0;

/// An agent's tab icon at 16 px, using the same resolver as a tab.
fn agent_icon(status: &AgentIntegrationStatus, colors: tterm_ui::tokens::palette::Colors) -> Div {
    div()
        .flex_shrink_0()
        .mt(px(1.0))
        .child(tab_icon_glyph(TabIconGlyphProps {
            icon: &status.icon,
            color: &status.color,
            fallback_color: hsla(colors.foreground, 1.0),
            size: LOGO_SIZE,
            local_badge: false,
            badge_fg: hsla(colors.background, 1.0),
            badge_bg: hsla(colors.foreground, 1.0),
        }))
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
fn note_key(status: &AgentIntegrationStatus) -> Option<TranslationKey> {
    if status.state == IntegrationState::NotInstalled {
        return None;
    }
    match status.note {
        Some(AgentNote::Codex) => Some(keys::notifications::AGENTS_NOTES_CODEX),
        Some(AgentNote::OpenCode) => Some(keys::notifications::AGENTS_NOTES_OPEN_CODE),
        None => None,
    }
}

/// What the page says one agent's integration is doing.
fn describe<T: AgentRowHost>(
    host: &T,
    status: &AgentIntegrationStatus,
    cx: &mut Context<T>,
) -> String {
    let name = status.display_name.as_str();
    let path = status.config_path.as_str();
    if let Some(error) = status.error.as_deref() {
        return host.row_text_args(
            cx,
            keys::notifications::AGENTS_READ_FAILED,
            &[("error", ArgumentValue::Text(error))],
        );
    }
    if status.kind == IntegrationKind::Manual {
        return host.row_text_args(
            cx,
            keys::notifications::AGENTS_MANUAL_DESC,
            &[("agent", ArgumentValue::Text(name))],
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
    if status.kind == IntegrationKind::Manual {
        return host.row_text(cx, keys::notifications::AGENTS_PROTOCOL_DESC);
    }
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
