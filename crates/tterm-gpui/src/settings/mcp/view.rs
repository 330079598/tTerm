//! The AI access (MCP) page shell, master switch, status and copy controls.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::config::mcp_file::McpSettings;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::mcp::McpAccessLevel;
use tterm_mcp::endpoint::registry::ConnectedClient;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{COPY, PLUG, SERVER};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::components::tabs::{self, TriggerState};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::state::McpSubTab;
use super::{
    CLIENT_DISCONNECT_PREFIX, CLIENT_ROW_PREFIX, CLIENTS_TITLE_ID, COPY_BUTTON_ID, COPY_COPIED_ID,
    COPY_ERROR_ID, COPY_SECTION_ID, GRANTS_ERROR_ID, LOAD_ERROR_ID, LOADING_ID, MASTER_ROW_ID,
    MASTER_SECTION_ID, MASTER_SWITCH_ID, MCP_TAB_AUDIT_ID, MCP_TAB_BAR_ID, MCP_TAB_GRANTS_ID,
    MCP_TAB_OVERVIEW_ID, MCP_TAB_POLICY_ID, NO_CLIENTS_ID, PAGE_ID, REMOTE_CLIENT_BADGE_PREFIX,
    SAVE_ERROR_ID, STATUS_BADGE_ID, STATUS_ERROR_ID, STATUS_SECTION_ID,
};

pub(super) fn render(
    page: &mut McpSetting,
    window: &mut Window,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let theme = page.theme;
    let colors = theme.colors;
    let typography = page.typography(cx);
    let mut root = div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(24.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(page_header(page, cx));
    if let Some(error) = page.state.load_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::LOAD_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        return root
            .child(alert(theme, LOAD_ERROR_ID, &text))
            .into_any_element();
    }
    if let Some(error) = page.state.save_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::SAVE_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        root = root.child(alert(theme, SAVE_ERROR_ID, &text));
    }
    if let Some(error) = page.state.grants_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::GRANTS_SAVE_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        root = root.child(alert(theme, GRANTS_ERROR_ID, &text));
    }
    let Some(settings) = page.state.settings.clone() else {
        let loading = page.text(cx, keys::mcp::LOADING);
        return root
            .child(
                div()
                    .id(LOADING_ID)
                    .debug_selector(|| LOADING_ID.to_string())
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(loading),
            )
            .into_any_element();
    };
    page.sync_timeout(window, cx);
    root = root
        .child(master_section(page, settings.enabled, typography, cx))
        .child(tab_bar(page, cx))
        .child(active_content(page, window, &settings, typography, cx));
    root.into_any_element()
}

fn page_header(page: &mut McpSetting, cx: &mut Context<McpSetting>) -> Div {
    let colors = page.theme.colors;
    let title = page.text(cx, keys::mcp::TITLE);
    let description = page.text(cx, keys::mcp::DESCRIPTION);
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        )
}

fn active_content(
    page: &mut McpSetting,
    window: &mut Window,
    settings: &McpSettings,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    match page.state.active_tab {
        McpSubTab::Overview => overview_content(page, typography, cx),
        McpSubTab::Policy => {
            let content = div()
                .flex()
                .flex_col()
                .gap(px(24.0))
                .child(super::policy_view::render(
                    page, window, settings, typography, cx,
                ));
            content
                .child(page.remote_section(window, cx))
                .into_any_element()
        }
        McpSubTab::Grants => {
            super::grants_view::render(page, window, settings, typography, cx).into_any_element()
        }
        McpSubTab::Audit => {
            super::audit_view::render(page, window, typography, cx).into_any_element()
        }
    }
}

fn overview_content(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(24.0))
        .child(status_section(page, typography, cx))
        .child(super::setup::render(page, typography, cx))
        .child(copy_section(page, typography, cx));
    if page.state.copied {
        let copied = page.text(cx, keys::mcp::COPIED);
        content = content.child(
            div()
                .id(COPY_COPIED_ID)
                .debug_selector(|| COPY_COPIED_ID.to_string())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(page.theme.colors.success, 1.0))
                .child(copied),
        );
    }
    if let Some(error) = page.state.copy_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::COPY_EXECUTABLE_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        content = content.child(alert(page.theme, COPY_ERROR_ID, &text));
    }
    content.into_any_element()
}

fn tab_bar(page: &mut McpSetting, cx: &mut Context<McpSetting>) -> Stateful<Div> {
    let theme = page.theme;
    let geometry = tabs::style(true);
    let active_tab = page.state.active_tab;
    let mut row = div().flex().items_center();
    let tab_specs = [
        (
            McpSubTab::Overview,
            MCP_TAB_OVERVIEW_ID,
            keys::mcp::TAB_OVERVIEW,
        ),
        (McpSubTab::Policy, MCP_TAB_POLICY_ID, keys::mcp::TAB_POLICY),
        (McpSubTab::Grants, MCP_TAB_GRANTS_ID, keys::mcp::TAB_GRANTS),
        (McpSubTab::Audit, MCP_TAB_AUDIT_ID, keys::mcp::TAB_AUDIT),
    ];
    for (tab, id, label_key) in tab_specs {
        let label = page.text(cx, label_key);
        let owner = cx.weak_entity();
        let trigger = tabs::trigger(
            id,
            label,
            TriggerState {
                active: active_tab == tab,
                ..TriggerState::default()
            },
            theme,
            move |_, _, app| {
                let _ = owner.update(app, |this, cx| this.select_tab(tab, cx));
            },
        )
        .geometry(geometry);
        row = row.child(
            div()
                .flex_none()
                .debug_selector(move || id.to_string())
                .child(trigger),
        );
    }
    let list = tabs::list(theme, geometry, row);
    div()
        .id(MCP_TAB_BAR_ID)
        .debug_selector(|| MCP_TAB_BAR_ID.to_string())
        .flex_none()
        .child(list)
}

fn master_section(
    page: &mut McpSetting,
    enabled: bool,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let title = page.text(cx, keys::mcp::MASTER_TITLE);
    let description = page.text(cx, keys::mcp::MASTER_DESCRIPTION);
    let row = switch_row(
        theme,
        typography,
        SwitchRowSpec {
            row_id: MASTER_ROW_ID,
            switch_id: MASTER_SWITCH_ID,
            title,
            description,
            checked: enabled,
            disabled: page.state.saving,
        },
        |this, next, cx| this.set_master_switch(next, cx),
        cx,
    );
    let listening = page.state.listening;
    let status_text = page.text(
        cx,
        if listening {
            keys::mcp::LISTENING
        } else {
            keys::mcp::NOT_LISTENING
        },
    );
    let status_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(page.text(cx, keys::mcp::STATUS_TITLE)),
        )
        .child(badge(
            theme,
            STATUS_BADGE_ID.to_string(),
            status_text,
            listening,
        ));
    settings_section(
        SettingsSectionSpec {
            id: MASTER_SECTION_ID,
            icon: Some(PLUG),
            title: page.text(cx, keys::mcp::MASTER_TITLE),
            description: None,
            theme,
            typography,
        },
        vec![row.into_any_element(), status_row.into_any_element()],
    )
}

fn status_section(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let mut rows = Vec::new();
    let available = page.state.endpoint_available;
    let mut status_card = card(theme).p(px(14.0)).flex().flex_col().gap(px(10.0));
    if !available {
        let text = page.text(cx, keys::mcp::ENDPOINT_UNAVAILABLE);
        status_card = status_card.child(muted_line(theme, &text));
    }
    if let Some(error) = page.state.last_start_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::START_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        status_card = status_card.child(alert(theme, STATUS_ERROR_ID, &text));
    }
    if let Some(error) = page.state.endpoint_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::ENDPOINT_OPERATION_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        status_card = status_card.child(alert(theme, STATUS_ERROR_ID, &text));
    }
    let clients_title = page.text(cx, keys::mcp::CLIENTS_TITLE);
    status_card = status_card.child(
        div()
            .id(CLIENTS_TITLE_ID)
            .debug_selector(|| CLIENTS_TITLE_ID.to_string())
            .pt(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(600.0))
            .child(clients_title),
    );
    if page.state.clients.is_empty() {
        let empty = page.text(cx, keys::mcp::NO_CLIENTS);
        status_card = status_card.child(
            div()
                .id(NO_CLIENTS_ID)
                .debug_selector(|| NO_CLIENTS_ID.to_string())
                .child(muted_line(theme, &empty)),
        );
    } else {
        let clients = page.state.clients.clone();
        for client in clients {
            status_card = status_card.child(client_row(page, &client, cx));
        }
    }
    rows.push(status_card.into_any_element());
    settings_section(
        SettingsSectionSpec {
            id: STATUS_SECTION_ID,
            icon: Some(SERVER),
            title: page.text(cx, keys::mcp::STATUS_TITLE),
            description: Some(page.text(cx, keys::mcp::STATUS_DESCRIPTION)),
            theme,
            typography,
        },
        rows,
    )
}

fn client_row(
    page: &mut McpSetting,
    client: &ConnectedClient,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let unknown = page.text(cx, keys::mcp::UNKNOWN);
    let client_id = client.connection_id.clone();
    let row_id = format!("{CLIENT_ROW_PREFIX}{client_id}");
    let disconnect_id = format!("{CLIENT_DISCONNECT_PREFIX}{client_id}");
    let name = display_or_unknown(client.client_name.as_deref(), &unknown);
    let version = display_or_unknown(client.client_version.as_deref(), &unknown);
    let parent = parent_text(client, &unknown);
    let connected = format_connected_time(client.connected_at, &unknown);
    let calls = client.call_count.to_string();
    let name_label = page.text(cx, keys::mcp::CLIENT_NAME);
    let version_label = page.text(cx, keys::mcp::CLIENT_VERSION);
    let parent_label = page.text(cx, keys::mcp::PARENT_PROCESS);
    let connected_label = page.text(cx, keys::mcp::CONNECTED_AT);
    let calls_label = page.text(cx, keys::mcp::CALL_COUNT);
    let disconnect = page.text(cx, keys::mcp::DISCONNECT);
    let disabled = page.state.saving;
    let target = client_id;
    let button = button(
        disconnect_id.clone(),
        disconnect.clone(),
        Variant::Outline,
        ButtonSize::Xs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || disconnect_id.clone())
    .role(Role::Button)
    .aria_label(disconnect)
    .on_click(cx.listener(move |this, _, _, cx| {
        this.disconnect_client(target.clone(), cx);
    }));
    let fields = [
        (name_label, name),
        (version_label, version),
        (parent_label, parent),
        (connected_label, connected),
        (calls_label, calls),
    ];
    let mut details = div().flex().flex_col().gap(px(2.0));
    if client.is_remote {
        let label = page.text(cx, keys::mcp::REMOTE_CLIENT_BADGE);
        let text = match client.remote_addr.as_deref().map(str::trim) {
            Some(addr) if !addr.is_empty() => format!("{label} · {addr}"),
            _ => label,
        };
        let badge_id = format!("{REMOTE_CLIENT_BADGE_PREFIX}{}", client.connection_id);
        details = details.child(badge(theme, badge_id, text, true));
    }
    for (label, value) in fields {
        details = details.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(format!("{label}: {value}")),
        );
    }
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .pt(px(8.0))
        .border_t(px(1.0))
        .border_color(hsla(colors.border, 0.6))
        .child(div().flex_1().min_w(px(0.0)).child(details))
        .child(div().flex_none().child(button))
}

fn copy_section(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let label = page.text(cx, keys::mcp::COPY_BUTTON);
    let disabled = page.state.saving;
    let button = button(
        COPY_BUTTON_ID,
        label.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| COPY_BUTTON_ID.to_string())
    .role(Role::Button)
    .aria_label(label)
    .on_click(cx.listener(|this, _, _, cx| this.copy_configuration(cx)));
    let row = settings_row(SettingsRowSpec {
        id: "settings-mcp-copy-row",
        title: page.text(cx, keys::mcp::COPY_TITLE),
        description: Some(page.text(cx, keys::mcp::COPY_DESCRIPTION)),
        icon: None,
        action: Some(button.into_any_element()),
        body: None,
        theme,
        typography,
    });
    settings_section(
        SettingsSectionSpec {
            id: COPY_SECTION_ID,
            icon: Some(COPY),
            title: page.text(cx, keys::mcp::COPY_TITLE),
            description: None,
            theme,
            typography,
        },
        vec![row.into_any_element()],
    )
}

fn display_or_unknown(value: Option<&str>, unknown: &str) -> String {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(unknown)
        .to_string()
}

fn parent_text(client: &ConnectedClient, unknown: &str) -> String {
    display_or_unknown(client.parent_name.as_deref(), unknown)
}

fn format_connected_time(seconds: u64, unknown: &str) -> String {
    chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| unknown.to_string())
}

fn muted_line(theme: Theme, text: &str) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text.to_string())
}

/// One labelled row whose control is a switch.
pub(super) struct SwitchRowSpec {
    pub(super) row_id: &'static str,
    pub(super) switch_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) checked: bool,
    pub(super) disabled: bool,
}

pub(super) fn switch_row(
    theme: Theme,
    typography: UiTypography,
    spec: SwitchRowSpec,
    on_change: impl Fn(&mut McpSetting, bool, &mut Context<McpSetting>) + 'static,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let SwitchRowSpec {
        row_id,
        switch_id,
        title,
        description,
        checked,
        disabled,
    } = spec;
    let entity = cx.entity().downgrade();
    let id = switch_id.to_string();
    let label = title.clone();
    let control = switch(
        id.clone(),
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| on_change(this, next, cx));
        },
    )
    .debug_selector(move || id.clone())
    .flex_shrink_0()
    .accessibility_label(label);
    settings_row(SettingsRowSpec {
        id: row_id,
        title,
        description: Some(description),
        icon: None,
        action: Some(control.into_any_element()),
        body: None,
        theme,
        typography,
    })
}

/// A bordered destructive message for an operation that failed.
pub(super) fn alert(theme: Theme, id: &'static str, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.5))
        .bg(hsla(colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(text.to_string())
}

/// A compact state badge.
pub(super) fn badge(theme: Theme, id: String, text: String, emphasised: bool) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .px(px(8.0))
        .py(px(2.0))
        .rounded_full()
        .border(px(1.0))
        .border_color(hsla(
            if emphasised {
                colors.ring
            } else {
                colors.border
            },
            1.0,
        ))
        .when(emphasised, |badge| badge.bg(hsla(colors.primary, 0.1)))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(text)
}

/// One single-choice option, drawn as a bordered chip.
pub(super) fn option_chip(
    theme: Theme,
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    cx: &mut Context<McpSetting>,
    on_click: impl Fn(&mut McpSetting, &mut Window, &mut Context<McpSetting>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .when(!disabled, |chip| chip.cursor_pointer())
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .child(label)
}

pub(super) fn level_key(level: McpAccessLevel) -> TranslationKey {
    match level {
        McpAccessLevel::Hidden => keys::mcp::LEVEL_HIDDEN,
        McpAccessLevel::ReadOnly => keys::mcp::LEVEL_READ_ONLY,
        McpAccessLevel::Confirm => keys::mcp::LEVEL_CONFIRM,
        McpAccessLevel::Trusted => keys::mcp::LEVEL_TRUSTED,
        McpAccessLevel::FullyTrusted => keys::mcp::LEVEL_FULLY_TRUSTED,
    }
}

impl McpSetting {
    /// Switches to the MCP sub-tab that owns a localized search result title.
    pub(crate) fn select_tab_for_search_title(&mut self, title: &str, cx: &mut Context<Self>) {
        let policy_keys = [
            keys::mcp::POLICY_TITLE,
            keys::mcp::DEFAULT_ACCESS,
            keys::mcp::ACCESS_CEILING,
            keys::mcp::CAPABILITIES_TITLE,
            keys::mcp::LOCAL_PATHS_TITLE,
            keys::mcp::LOCAL_SESSIONS_VISIBLE,
            keys::mcp::EXPOSE_ADDRESSES,
            keys::mcp::POLICY_APPROVAL_TIMEOUT,
            keys::mcp::REMOTE_TITLE,
        ];
        let tab = if self.text(cx, keys::mcp::GRANTS_TITLE).as_str() == title {
            McpSubTab::Grants
        } else if self.text(cx, keys::mcp::AUDIT_TITLE).as_str() == title {
            McpSubTab::Audit
        } else if policy_keys
            .iter()
            .any(|key| self.text(cx, *key).as_str() == title)
        {
            McpSubTab::Policy
        } else {
            McpSubTab::Overview
        };
        self.select_tab(tab, cx);
    }
}
