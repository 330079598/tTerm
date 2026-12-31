//! The title-bar MCP activity indicator, its popover and client actions.
//!
//! Everything the indicator displays comes from `McpActivitySnapshot`, which
//! already omits tool arguments, stdin, file contents, passwords and errors.
//! Self-reported names are still escaped and length-limited before display.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, MouseButton, Role, SharedString, div, px, relative,
};
use tterm_core::app_context;
use tterm_core::background::tray;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::mcp::{
    TOOL_LIST_TUNNELS, TOOL_READ_SESSION, TOOL_RUN_COMMAND, TOOL_SFTP_LIST, TOOL_SFTP_MKDIR,
    TOOL_SFTP_READ, TOOL_SFTP_REMOVE, TOOL_SFTP_RENAME, TOOL_SFTP_STAT, TOOL_SFTP_WRITE,
    TOOL_START_TUNNEL, TOOL_STOP_TUNNEL, ToolClass,
};
use tterm_core::services::AppServices;
use tterm_mcp::endpoint::activity::McpActivitySnapshot;
use tterm_mcp::tools::registry::tool_class;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{BOT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::components::surface::modal_shadow;
use tterm_ui::tokens::gpui::hsla;

use super::approval::escape::visible_text;
use super::endpoint_host::McpEndpointHost;
use crate::app::window::Prototype;
use crate::locale::Locale;

/// The title-bar trigger's stable debug selector and id.
pub(crate) const INDICATOR_ID: &str = "mcp-activity-indicator";
/// How often the indicator refreshes from the endpoint controller.
const REFRESH_INTERVAL: Duration = Duration::from_millis(1000);
/// The longest self-reported or saved name shown in the UI.
const MAX_NAME_CHARS: usize = 64;
const POPOVER_WIDTH: f32 = 340.0;
const POPOVER_BACKDROP_ID: &str = "mcp-activity-popover-backdrop";
const POPOVER_ID: &str = "mcp-activity-popover";
const DISCONNECT_ALL_ID: &str = "mcp-activity-disconnect-all";
const REVOKE_PREFIX: &str = "mcp-grant-revoke-";

/// Whether the indicator shows and whether it animates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndicatorModel {
    /// The icon is visible while at least one client is connected.
    pub visible: bool,
    /// The icon animates while at least one call is in progress.
    pub animating: bool,
}

impl IndicatorModel {
    /// Builds the indicator state from one snapshot.
    pub(crate) fn from_snapshot(snapshot: &McpActivitySnapshot) -> Self {
        Self {
            visible: !snapshot.clients.is_empty(),
            animating: !snapshot.active_calls.is_empty(),
        }
    }
}

/// The latest snapshot and popover state kept by one window.
#[derive(Default)]
pub(crate) struct McpIndicatorState {
    snapshot: Option<McpActivitySnapshot>,
    popover_open: bool,
    polling: bool,
}

/// One active temporary grant as the popover shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GrantRow {
    pub(crate) connection_id: String,
    pub(crate) host_id: String,
    pub(crate) tool_class: ToolClass,
    /// The escaped client name, host name, tool label and countdown.
    pub(crate) client: String,
    pub(crate) host: String,
    pub(crate) tool: String,
    pub(crate) countdown: String,
}

/// Escapes and shortens an untrusted or saved name for a single-line label.
pub(crate) fn safe_display(raw: Option<&str>, fallback: &str) -> String {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return fallback.to_string();
    };
    let escaped = visible_text(raw).replace('\n', " ");
    let mut chars = escaped.chars();
    let mut limited: String = chars.by_ref().take(MAX_NAME_CHARS).collect();
    if chars.next().is_some() {
        limited.push('…');
    }
    limited
}

fn translate(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an MCP indicator label: {error}");
        key.as_str().to_string()
    })
}

fn translate_with(
    locale: &Locale,
    key: TranslationKey,
    arguments: &[(&str, ArgumentValue<'_>)],
) -> String {
    locale
        .translate(TranslationRequest::new(key).arguments(arguments))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an MCP indicator label: {error}");
            key.as_str().to_string()
        })
}

fn action_for(tool_name: &str) -> (TranslationKey, bool) {
    match tool_name {
        TOOL_RUN_COMMAND => (keys::mcp::INDICATOR_ACTION_EXEC, true),
        TOOL_SFTP_WRITE | TOOL_SFTP_MKDIR | TOOL_SFTP_REMOVE | TOOL_SFTP_RENAME => {
            (keys::mcp::INDICATOR_ACTION_WRITE, true)
        }
        TOOL_READ_SESSION => (keys::mcp::INDICATOR_ACTION_SESSION_READ, true),
        TOOL_START_TUNNEL => (keys::mcp::INDICATOR_ACTION_START_TUNNEL, true),
        TOOL_STOP_TUNNEL => (keys::mcp::INDICATOR_ACTION_STOP_TUNNEL, true),
        TOOL_LIST_TUNNELS => (keys::mcp::INDICATOR_ACTION_INVENTORY, false),
        TOOL_SFTP_LIST | TOOL_SFTP_STAT | TOOL_SFTP_READ => {
            (keys::mcp::INDICATOR_ACTION_READ, true)
        }
        _ => match tool_class(tool_name) {
            Some(ToolClass::Exec) => (keys::mcp::INDICATOR_ACTION_EXEC, true),
            Some(ToolClass::Write) => (keys::mcp::INDICATOR_ACTION_WRITE, true),
            Some(ToolClass::SessionRead) => (keys::mcp::INDICATOR_ACTION_SESSION_READ, true),
            Some(ToolClass::SessionWrite) => (keys::mcp::INDICATOR_ACTION_SESSION_WRITE, true),
            Some(ToolClass::Read) => (keys::mcp::INDICATOR_ACTION_READ, true),
            Some(ToolClass::Inventory) => (keys::mcp::INDICATOR_ACTION_INVENTORY, false),
            Some(ToolClass::UiHandoff) | None => (keys::mcp::INDICATOR_ACTION_GENERIC, false),
        },
    }
}

fn client_name(locale: &Locale, raw: Option<&str>) -> String {
    let fallback = translate(locale, keys::mcp::INDICATOR_CLIENT_FALLBACK);
    safe_display(raw, &fallback)
}

fn target_name(locale: &Locale, raw: Option<&str>) -> String {
    let fallback = translate(locale, keys::mcp::APPROVAL_LOCAL_TARGET);
    safe_display(raw, &fallback)
}

/// The hover text for a snapshot, or `None` while no client is connected.
///
/// It names only the client, the tool action and the host; it never includes
/// a command, stdin, content, path, password or error.
pub(crate) fn hover_text(locale: &Locale, snapshot: &McpActivitySnapshot) -> Option<String> {
    if let Some(call) = snapshot.active_calls.first() {
        let client = client_name(locale, call.client_name.as_deref());
        let (key, needs_target) = action_for(&call.tool_name);
        let action = if needs_target {
            let target = target_name(locale, call.host_name.as_deref());
            translate_with(locale, key, &[("target", ArgumentValue::Text(&target))])
        } else {
            translate(locale, key)
        };
        return Some(translate_with(
            locale,
            keys::mcp::INDICATOR_HOVER_RUNNING,
            &[
                ("client", ArgumentValue::Text(&client)),
                ("action", ArgumentValue::Text(&action)),
            ],
        ));
    }
    let client = snapshot.clients.first()?;
    let name = client_name(locale, client.client_name.as_deref());
    Some(translate_with(
        locale,
        keys::mcp::INDICATOR_HOVER_IDLE,
        &[("client", ArgumentValue::Text(&name))],
    ))
}

/// The display label of each connected client, marking remote clients and
/// their peer address when present.
pub(crate) fn client_labels(locale: &Locale, snapshot: &McpActivitySnapshot) -> Vec<String> {
    let remote_badge = translate(locale, keys::mcp::REMOTE_CLIENT_BADGE);
    snapshot
        .clients
        .iter()
        .map(|client| {
            let name = client_name(locale, client.client_name.as_deref());
            if !client.is_remote {
                return name;
            }
            match client
                .remote_addr
                .as_deref()
                .map(str::trim)
                .filter(|addr| !addr.is_empty())
            {
                Some(addr) => format!(
                    "{name} · {remote_badge} ({})",
                    safe_display(Some(addr), addr)
                ),
                None => format!("{name} · {remote_badge}"),
            }
        })
        .collect()
}

fn grant_tool_label(locale: &Locale, tool_class: ToolClass) -> String {
    let key = match tool_class {
        ToolClass::Exec => keys::mcp::INDICATOR_GRANT_EXEC,
        ToolClass::Write => keys::mcp::INDICATOR_GRANT_WRITE,
        ToolClass::SessionRead => keys::mcp::INDICATOR_GRANT_SESSION_READ,
        _ => keys::mcp::INDICATOR_GRANT_OTHER,
    };
    translate(locale, key)
}

/// Formats one remaining grant duration as `m:ss`.
pub(crate) fn format_countdown(remaining_secs: u64) -> String {
    format!("{}:{:02}", remaining_secs / 60, remaining_secs % 60)
}

/// The active temporary grants as rows with a countdown.
pub(crate) fn grant_rows(
    locale: &Locale,
    snapshot: &McpActivitySnapshot,
    now_secs: u64,
) -> Vec<GrantRow> {
    snapshot
        .active_grants
        .iter()
        .filter_map(|grant| {
            let remaining = grant.expires_at_secs.saturating_sub(now_secs);
            (remaining > 0).then(|| GrantRow {
                connection_id: grant.connection_id.clone(),
                host_id: grant.host_id.clone(),
                tool_class: grant.tool_class,
                client: client_name(locale, grant.client_name.as_deref()),
                host: safe_display(
                    Some(grant.host_name.as_deref().unwrap_or(grant.host_id.as_str())),
                    grant.host_id.as_str(),
                ),
                tool: grant_tool_label(locale, grant.tool_class),
                countdown: format_countdown(remaining),
            })
        })
        .collect()
}

/// Revokes one temporary grant through the endpoint controller.
pub(crate) fn perform_revoke(
    host: &McpEndpointHost,
    connection_id: &str,
    host_id: &str,
    tool_class: ToolClass,
) -> bool {
    host.revoke_grant(connection_id, host_id, tool_class)
}

/// Disconnects every client and turns MCP off through the endpoint controller.
pub(crate) async fn perform_disconnect_all(host: &McpEndpointHost) -> Result<(), String> {
    host.disconnect_all().await
}

/// Updates the tray's cached MCP switch and rebuilds its menu when it changed.
pub(crate) fn sync_tray_mcp_enabled(services: &AppServices, enabled: bool) {
    services.app.tray.set_mcp_enabled(enabled);
    tray::refresh_tunnels(&app_context::tray(services));
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

impl Prototype {
    /// Starts the background refresh loop and reads the first snapshot.
    pub(crate) fn start_mcp_indicator(&mut self, cx: &mut Context<Self>) {
        if self.mcp_indicator.polling {
            return;
        }
        self.mcp_indicator.polling = true;
        self.refresh_mcp_indicator(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(REFRESH_INTERVAL).await;
                let alive = this.update(cx, |this, cx| this.refresh_mcp_indicator(cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads the endpoint snapshot and repaints when it changed or a countdown
    /// is on screen.
    fn refresh_mcp_indicator(&mut self, cx: &mut Context<Self>) {
        let snapshot = McpEndpointHost::from_app(cx).map(|host| host.activity_snapshot());
        let changed = snapshot != self.mcp_indicator.snapshot;
        let countdown_visible = self.mcp_indicator.popover_open && snapshot.is_some();
        if !changed && !countdown_visible {
            return;
        }
        self.mcp_indicator.snapshot = snapshot;
        self.close_popover_without_clients();
        cx.notify();
    }

    /// Forces one immediate snapshot refresh after a local action.
    pub(crate) fn refresh_mcp_indicator_now(&mut self, cx: &mut Context<Self>) {
        let snapshot = McpEndpointHost::from_app(cx).map(|host| host.activity_snapshot());
        self.mcp_indicator.snapshot = snapshot;
        self.close_popover_without_clients();
        cx.notify();
    }

    fn close_popover_without_clients(&mut self) {
        if self
            .mcp_indicator
            .snapshot
            .as_ref()
            .is_none_or(|snapshot| snapshot.clients.is_empty())
        {
            self.mcp_indicator.popover_open = false;
        }
    }

    /// The small title-bar activity button, or an empty element while hidden.
    ///
    /// The indicator lives in the window's title bar rather than the tray, so
    /// it stays available when the tray icon is absent.
    pub(crate) fn mcp_indicator_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(snapshot) = self.mcp_indicator.snapshot.as_ref() else {
            return div().into_any_element();
        };
        let model = IndicatorModel::from_snapshot(snapshot);
        if !model.visible {
            return div().into_any_element();
        }
        let hover = {
            let locale = self.mcp_locale();
            let locale = locale.read(cx);
            hover_text(locale, snapshot).unwrap_or_default()
        };
        let label: SharedString = hover.clone().into();
        let tooltip_label: SharedString = hover.into();
        let theme = self.mcp_theme();
        let active = self.mcp_indicator.popover_open;
        let muted = hsla(theme.colors.muted_foreground, 1.0);
        let foreground = hsla(theme.colors.foreground, 1.0);
        let color = if active { foreground } else { muted };
        let glyph: AnyElement = if model.animating {
            spinner(
                format!("{INDICATOR_ID}-spinner"),
                WorkingStyle::Ring,
                14.0,
                color,
            )
        } else {
            icon(BOT, color, 14.0).into_any_element()
        };
        let button = div()
            .id(INDICATOR_ID)
            .debug_selector(|| INDICATOR_ID.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .when(active, |button| button.bg(hsla(theme.colors.muted, 1.0)))
            .when(!active, |button| {
                button.hover(move |style| style.bg(hsla(theme.colors.muted, 1.0)))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.mcp_indicator.popover_open = !this.mcp_indicator.popover_open;
                cx.notify();
            }))
            .child(glyph);
        button.into_any_element()
    }

    /// The activity popover, anchored below the title bar while open.
    pub(crate) fn mcp_indicator_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.mcp_indicator.popover_open {
            return None;
        }
        let snapshot = self.mcp_indicator.snapshot.clone()?;
        if snapshot.clients.is_empty() {
            return None;
        }
        let now = unix_now_secs();
        let (title, clients_heading, grants_heading, no_grants, revoke, disconnect, close) = {
            let locale_entity = self.mcp_locale();
            let locale = locale_entity.read(cx);
            (
                translate(locale, keys::mcp::INDICATOR_TITLE),
                translate(locale, keys::mcp::INDICATOR_CONNECTED_CLIENTS),
                translate(locale, keys::mcp::INDICATOR_GRANTS),
                translate(locale, keys::mcp::INDICATOR_NO_GRANTS),
                translate(locale, keys::mcp::INDICATOR_REVOKE),
                translate(locale, keys::mcp::INDICATOR_DISCONNECT_ALL),
                translate(locale, keys::COMMON_CLOSE),
            )
        };
        let (clients, grants) = {
            let locale_entity = self.mcp_locale();
            let locale = locale_entity.read(cx);
            (
                client_labels(locale, &snapshot),
                grant_rows(locale, &snapshot, now),
            )
        };
        let theme = self.mcp_theme();
        let colors = theme.colors;
        let header = self.popover_header(title, close, cx);
        let body = div()
            .id("mcp-activity-popover-body")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .child(self.popover_clients_section(clients_heading, clients))
            .child(self.popover_grants_section(grants_heading, no_grants, grants, revoke, cx))
            .child(self.popover_footer(disconnect, cx));
        let card = div()
            .id(POPOVER_ID)
            .debug_selector(|| POPOVER_ID.to_string())
            .role(Role::Dialog)
            .absolute()
            .top(px(40.0))
            .right(px(8.0))
            .w(px(POPOVER_WIDTH))
            .max_w(relative(0.95))
            .max_h(relative(0.92))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(ScrollContainer::with_vertical_scrollbar(
                "mcp-activity-popover-scroll",
                body,
            ));
        Some(
            div()
                .id(POPOVER_BACKDROP_ID)
                .debug_selector(|| POPOVER_BACKDROP_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.mcp_indicator.popover_open = false;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn popover_header(&self, title: String, close_label: String, cx: &mut Context<Self>) -> Div {
        let theme = self.mcp_theme();
        let colors = theme.colors;
        let close_aria = close_label.clone();
        let close_button = div()
            .id("mcp-activity-popover-close")
            .debug_selector(|| "mcp-activity-popover-close".to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(close_aria)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.mcp_indicator.popover_open = false;
                cx.notify();
            }))
            .action_icon(X, hsla(colors.popover_foreground, 0.85), 12.0);
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w(px(0.0))
                    .child(icon(BOT, hsla(colors.primary, 1.0), 14.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    ),
            )
            .child(close_button)
    }

    fn popover_clients_section(&self, heading: String, clients: Vec<String>) -> Div {
        let colors = self.mcp_theme().colors;
        let mut rows = div().flex().flex_col().gap(px(4.0));
        for client in clients {
            rows = rows.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(hsla(colors.muted, 0.5))
                    .text_size(px(12.0))
                    .child(client),
            );
        }
        section(heading, colors, rows)
    }

    fn popover_grants_section(
        &self,
        heading: String,
        empty: String,
        grants: Vec<GrantRow>,
        revoke_label: String,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.mcp_theme();
        let colors = theme.colors;
        let mut rows = div().flex().flex_col().gap(px(4.0));
        if grants.is_empty() {
            rows = rows.child(muted_line(colors, empty));
        }
        for (index, row) in grants.into_iter().enumerate() {
            let id = format!("{REVOKE_PREFIX}{index}");
            let selector = id.clone();
            let aria = revoke_label.clone();
            let revoke_row = row.clone();
            let revoke = button(
                id,
                revoke_label.clone(),
                Variant::Outline,
                ButtonSize::Xs,
                ButtonState::default(),
                theme,
            )
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(aria)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.revoke_mcp_grant(&revoke_row, cx);
            }));
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex_1()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .child(format!(
                                "{} · {} · {} · {}",
                                row.client, row.host, row.tool, row.countdown
                            )),
                    )
                    .child(revoke),
            );
        }
        section(heading, colors, rows)
    }

    fn popover_footer(&self, label: String, cx: &mut Context<Self>) -> Div {
        let theme = self.mcp_theme();
        let colors = theme.colors;
        let aria = label.clone();
        let disconnect = button(
            DISCONNECT_ALL_ID,
            label,
            Variant::Destructive,
            ButtonSize::Xs,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| DISCONNECT_ALL_ID.to_string())
        .role(Role::Button)
        .aria_label(aria)
        .on_click(cx.listener(|this, _, _, cx| this.disconnect_all_mcp(cx)));
        div()
            .flex()
            .justify_end()
            .pt(px(8.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(disconnect)
    }

    fn revoke_mcp_grant(&mut self, row: &GrantRow, cx: &mut Context<Self>) {
        if let Some(host) = McpEndpointHost::from_app(cx) {
            perform_revoke(&host, &row.connection_id, &row.host_id, row.tool_class);
        }
        self.refresh_mcp_indicator_now(cx);
    }

    /// Disconnects every AI client and turns MCP off off the UI thread.
    ///
    /// Shared by the popover and the tray's menu item, including the tray
    /// rebuild once the shutdown finishes.
    pub(crate) fn disconnect_all_mcp(&mut self, cx: &mut Context<Self>) {
        let services = self.mcp_services();
        let host = McpEndpointHost::from_app(cx);
        self.mcp_indicator.popover_open = false;
        cx.notify();
        let Some(host) = host else {
            sync_tray_mcp_enabled(&services, false);
            self.refresh_mcp_indicator_now(cx);
            return;
        };
        let runtime = services.shared.runtime.clone();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let result = perform_disconnect_all(&host).await;
            let _ = sender.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = receiver
                .await
                .unwrap_or_else(|_| Err("The MCP disconnect did not finish.".to_string()));
            if let Err(error) = result {
                eprintln!("tterm-gpui: failed to disconnect all MCP clients: {error}");
            }
            let _ = this.update(cx, |this, cx| {
                let services = this.mcp_services();
                let enabled = McpEndpointHost::from_app(cx)
                    .is_some_and(|host| host.activity_snapshot().enabled);
                sync_tray_mcp_enabled(&services, enabled);
                this.refresh_mcp_indicator_now(cx);
            });
        })
        .detach();
    }
}

fn section(heading: String, colors: tterm_ui::tokens::palette::Colors, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight(600.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(heading),
        )
        .child(body)
}

fn muted_line(colors: tterm_ui::tokens::palette::Colors, text: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}
