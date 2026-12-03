//! The buttons under each tunnel card's route.
//!
//! Each action reads the row it was drawn for, so a click always addresses the
//! rule visible at that moment. The styles follow the Tauri card: an outlined
//! Start, a destructive Stop and ghost row actions.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, div, px};
use tterm_core::events::tunnel::TunnelState;
use tterm_core::i18n::keys;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use super::super::data::TunnelRow;
use super::TunnelPageView;

impl TunnelPageView {
    pub(super) fn card_actions(&self, row: &TunnelRow, cx: &mut Context<Self>) -> Div {
        let interactive = self.is_interactive();
        let busy = self.busy_rule_id.as_deref() == Some(row.rule.id.as_str());
        let active = row.status.state.is_active();
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0));
        actions = actions.child(self.toggle_button(row, active, busy, interactive, cx));
        if row.rule.kind != TunnelKind::Remote && !row.host_missing {
            actions = actions.child(self.copy_button(row, busy, interactive, cx));
        }
        if interactive
            && row.rule.kind == TunnelKind::Local
            && row.status.state == TunnelState::Running
        {
            actions = actions.child(self.open_button(row, busy, cx));
        }
        actions = actions.child(self.edit_button(row, busy, interactive, cx));
        if has_lifetime(row) {
            actions = actions.child(self.reset_button(row, busy, interactive, cx));
        }
        actions.child(self.delete_button(row, busy, interactive, cx))
    }

    fn toggle_button(
        &self,
        row: &TunnelRow,
        active: bool,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-toggle-{}", row.rule.id);
        let label = self.text(
            cx,
            if active {
                keys::tunnels::STOP
            } else {
                keys::tunnels::START
            },
        );
        let disabled = !interactive || busy || (row.host_missing && !active);
        let rule = row.rule.clone();
        let mut toggle = button(
            id.clone(),
            label.clone(),
            if active {
                Variant::Destructive
            } else {
                Variant::Outline
            },
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            toggle = toggle.on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_rule(rule.clone(), window, cx);
            }));
        }
        toggle
    }

    fn copy_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-copy-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::COPY_ADDRESS);
        let address = client_address(&row.rule, row.status.bound_port);
        let disabled = !interactive || busy;
        let mut copy = button(
            id.clone(),
            label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            copy = copy.on_click(cx.listener(move |this, _, _, cx| {
                this.copy_address(address.clone(), cx);
            }));
        }
        copy
    }

    fn open_button(&self, row: &TunnelRow, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-open-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::OPEN_IN_BROWSER);
        let url = browser_url(&row.rule, row.status.bound_port);
        let disabled = busy;
        let mut open = button(
            id.clone(),
            label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            open = open.on_click(cx.listener(move |this, _, _, cx| {
                this.open_url(url.clone(), cx);
            }));
        }
        open
    }

    fn edit_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-edit-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::EDIT);
        let disabled = !interactive || busy;
        let rule = row.rule.clone();
        let mut edit = button(
            id.clone(),
            label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            edit = edit.on_click(cx.listener(move |this, _, window, cx| {
                this.open_editor(Some(&rule), window, cx);
            }));
        }
        edit
    }

    fn reset_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-reset-traffic-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::STATS_RESET);
        let disabled = !interactive || busy;
        let rule = row.rule.clone();
        let mut reset = button(
            id.clone(),
            label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            reset = reset.on_click(cx.listener(move |this, _, window, cx| {
                this.request_reset(rule.clone(), window, cx);
            }));
        }
        reset
    }

    fn delete_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = format!("tunnel-delete-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::DELETE);
        let disabled = !interactive || busy;
        let rule = row.rule.clone();
        let mut delete = button(
            id.clone(),
            label.clone(),
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label);
        if !disabled {
            delete = delete.on_click(cx.listener(move |this, _, window, cx| {
                this.request_delete(rule.clone(), window, cx);
            }));
        }
        delete
    }
}

/// Whether the rule has an all-time total worth resetting.
fn has_lifetime(row: &TunnelRow) -> bool {
    let lifetime = row.status.lifetime;
    lifetime.since.is_some()
        || lifetime.bytes_up > 0
        || lifetime.bytes_down > 0
        || lifetime.connections > 0
}

/// The `host:port` a client on this device connects to, mapping wildcard
/// listeners to loopback.
fn client_address(rule: &TunnelRule, bound_port: Option<u16>) -> String {
    endpoint(
        rule.bind_host.as_str(),
        bound_port.unwrap_or(rule.bind_port),
    )
}

/// The page a running local forward can open in a browser.
fn browser_url(rule: &TunnelRule, bound_port: Option<u16>) -> String {
    format!(
        "http://{}",
        endpoint(
            rule.bind_host.as_str(),
            bound_port.unwrap_or(rule.bind_port)
        )
    )
}

fn endpoint(host: &str, port: u16) -> String {
    let host = host.trim();
    let reachable = match host {
        "" | "*" | "0.0.0.0" | "::" | "[::]" => "127.0.0.1",
        other => other,
    };
    let rendered = if reachable.contains(':') && !reachable.starts_with('[') {
        format!("[{reachable}]")
    } else {
        reachable.to_string()
    };
    format!("{rendered}:{port}")
}
