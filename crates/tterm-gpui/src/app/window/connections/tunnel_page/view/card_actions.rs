//! The controls in each tunnel card's header.
//!
//! The reference card puts the row actions in the top-right corner and the
//! Start/Stop pill last, so the route and the statistics keep the full width
//! of the card. Each action reads the row it was drawn for, so a click always
//! addresses the rule visible at that moment.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, Role, Stateful, StatefulInteractiveElement, Window, div, px,
};
use tterm_core::events::tunnel::TunnelState;
use tterm_core::i18n::keys;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{COPY, EXTERNAL_LINK, PENCIL, PLAY, ROTATE_CCW, SQUARE, TRASH_2};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::super::data::TunnelRow;
use super::TunnelPageView;

/// Destinations whose local forward a browser can open.
const WEB_PORTS: [u16; 10] = [80, 443, 3000, 5000, 5173, 8000, 8080, 8443, 8888, 9090];
/// The web ports that speak TLS, so their URL uses `https`.
const HTTPS_PORTS: [u16; 2] = [443, 8443];
/// React's destructive button text is plain white whatever the theme says.
const WHITE: Hsl = Hsl::new(0.0, 0.0, 100.0);

impl TunnelPageView {
    /// The icon actions and the Start/Stop pill in the card's header.
    pub(super) fn card_actions(&self, row: &TunnelRow, cx: &mut Context<Self>) -> Div {
        let interactive = self.is_interactive();
        let busy = self.busy_rule_id.as_deref() == Some(row.rule.id.as_str());
        let active = row.status.state.is_active();
        let running = row.status.state == TunnelState::Running;
        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .text_size(px(12.0));
        if running
            && row.rule.kind == TunnelKind::Local
            && browser_url(&row.rule, row.status.bound_port).is_some()
        {
            actions = actions.child(self.open_button(row, busy, interactive, cx));
        }
        if running && row.rule.kind != TunnelKind::Remote && !row.host_missing {
            actions = actions.child(self.copy_button(row, busy, interactive, cx));
        }
        actions = actions.child(self.edit_button(row, busy, interactive, cx));
        actions = actions.child(self.delete_button(row, busy, interactive, cx));
        actions.child(self.toggle_button(row, active, busy, interactive, cx))
    }

    /// The labelled pill that starts or stops the rule.
    fn toggle_button(
        &self,
        row: &TunnelRow,
        active: bool,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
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
        let variant = if active {
            Variant::Destructive
        } else {
            Variant::Ghost
        };
        let mut toggle = button(
            id.clone(),
            "",
            variant,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || id.clone())
        .role(Role::Button)
        .aria_label(label.clone());
        if !active {
            // The reference start pill is a primary tint rather than a
            // filled button; Ghost keeps the surface clear for it.
            toggle = toggle
                .bg(hsla(colors.primary, 0.1))
                .border(px(1.0))
                .border_color(hsla(colors.primary, 0.3))
                .text_color(hsla(colors.primary, 1.0));
            if !disabled {
                toggle = toggle.hover(move |style| style.bg(hsla(colors.primary, 0.2)));
            }
        }
        let glyph = if active { SQUARE } else { PLAY };
        let glyph_color = if active { WHITE } else { colors.primary };
        toggle = toggle
            .action_icon_if(!disabled, glyph, hsla(glyph_color, 1.0), 12.0)
            .child(label);
        if !disabled {
            toggle = toggle.on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_rule(rule.clone(), window, cx);
            }));
        }
        toggle
    }

    /// The copy control, shown only while a running tunnel has an address a
    /// client on this device can dial.
    fn copy_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("tunnel-copy-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::COPY_ADDRESS);
        let address = client_address(&row.rule, row.status.bound_port).unwrap_or_default();
        let disabled = !interactive || busy;
        let tooltip = format!("{label} · {address}");
        let clicked = address.clone();
        self.icon_action(
            id,
            COPY,
            label,
            tooltip,
            disabled,
            cx.listener(move |this, _, _, cx| {
                this.copy_address(clicked.clone(), cx);
            }),
        )
    }

    /// The browser control, shown for a running local forward to a web port.
    fn open_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("tunnel-open-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::OPEN_IN_BROWSER);
        let url = browser_url(&row.rule, row.status.bound_port).unwrap_or_default();
        let disabled = !interactive || busy;
        let tooltip = format!("{label} · {url}");
        let clicked = url.clone();
        self.icon_action(
            id,
            EXTERNAL_LINK,
            label,
            tooltip,
            disabled,
            cx.listener(move |this, _, _, cx| {
                this.open_url(clicked.clone(), cx);
            }),
        )
    }

    fn edit_button(
        &self,
        row: &TunnelRow,
        busy: bool,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = format!("tunnel-edit-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::EDIT);
        let disabled = !interactive || busy;
        let rule = row.rule.clone();
        self.icon_action(
            id,
            PENCIL,
            label.clone(),
            label,
            disabled,
            cx.listener(move |this, _, window, cx| {
                this.open_editor(Some(&rule), window, cx);
            }),
        )
    }

    /// The compact reset control drawn inline in the card's lifetime footer.
    pub(super) fn reset_button(&self, row: &TunnelRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let id = format!("tunnel-reset-traffic-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::STATS_RESET);
        let disabled =
            !self.is_interactive() || self.busy_rule_id.as_deref() == Some(row.rule.id.as_str());
        let rule = row.rule.clone();
        let selector = id.clone();
        let tooltip = label.clone();
        let mut reset = button(
            id,
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .action_icon_if(!disabled, ROTATE_CCW, hsla(colors.foreground, 1.0), 14.0);
        if !disabled {
            reset = reset
                .hover(move |style| style.bg(hsla(colors.accent, 1.0)))
                .on_click(cx.listener(move |this, _, window, cx| {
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
        let colors = self.theme.colors;
        let id = format!("tunnel-delete-{}", row.rule.id);
        let label = self.text(cx, keys::tunnels::DELETE);
        let disabled = !interactive || busy;
        let rule = row.rule.clone();
        let selector = id.clone();
        let tooltip = label.clone();
        let mut delete = button(
            id,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .action_icon_if(!disabled, TRASH_2, hsla(colors.foreground, 1.0), 16.0);
        if !disabled {
            delete = delete
                .hover(move |style| style.bg(hsla(colors.destructive, 0.1)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.request_delete(rule.clone(), window, cx);
                }));
        }
        delete
    }

    /// One compact ghost icon button with a tooltip and accessible name.
    fn icon_action(
        &self,
        id: String,
        icon_data: &'static [u8],
        label: String,
        tooltip: String,
        disabled: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let selector = id.clone();
        let mut action = button(
            id,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .action_icon_if(!disabled, icon_data, hsla(colors.foreground, 1.0), 16.0);
        if !disabled {
            action = action
                .hover(move |style| style.bg(hsla(colors.accent, 1.0)))
                .on_click(on_click);
        }
        action
    }
}

/// What a client on this device dials: `host:port` for a local forward and a
/// `socks5h://` URL for a dynamic one. A remote forward listens on the
/// server, so there is nothing to copy here.
fn client_address(rule: &TunnelRule, bound_port: Option<u16>) -> Option<String> {
    let endpoint = endpoint(
        rule.bind_host.as_str(),
        bound_port.unwrap_or(rule.bind_port),
    );
    match rule.kind {
        TunnelKind::Local => Some(endpoint),
        TunnelKind::Dynamic => Some(format!("socks5h://{endpoint}")),
        TunnelKind::Remote => None,
    }
}

/// A URL worth opening in a browser: a running local forward to a web port,
/// with TLS on the ports that expect it.
fn browser_url(rule: &TunnelRule, bound_port: Option<u16>) -> Option<String> {
    if rule.kind != TunnelKind::Local || !WEB_PORTS.contains(&rule.dest_port) {
        return None;
    }
    let scheme = if HTTPS_PORTS.contains(&rule.dest_port) {
        "https"
    } else {
        "http"
    };
    Some(format!(
        "{scheme}://{}",
        endpoint(
            rule.bind_host.as_str(),
            bound_port.unwrap_or(rule.bind_port)
        )
    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(kind: TunnelKind, bind_host: &str, bind_port: u16, dest_port: u16) -> TunnelRule {
        TunnelRule {
            id: "rule".to_string(),
            name: "rule".to_string(),
            profile_id: "profile".to_string(),
            kind,
            bind_host: bind_host.to_string(),
            bind_port,
            dest_host: "db.internal".to_string(),
            dest_port,
            auto_start: false,
        }
    }

    #[test]
    fn a_local_forward_copies_the_reachable_endpoint() {
        let local = rule(TunnelKind::Local, "0.0.0.0", 5432, 5432);
        assert_eq!(
            client_address(&local, None).as_deref(),
            Some("127.0.0.1:5432")
        );
        assert_eq!(
            client_address(&local, Some(6500)).as_deref(),
            Some("127.0.0.1:6500"),
            "the port the manager bound is what a client dials"
        );
    }

    #[test]
    fn a_dynamic_forward_copies_a_socks_url_and_a_remote_one_nothing() {
        let dynamic = rule(TunnelKind::Dynamic, "::1", 1080, 0);
        assert_eq!(
            client_address(&dynamic, None).as_deref(),
            Some("socks5h://[::1]:1080")
        );
        let remote = rule(TunnelKind::Remote, "127.0.0.1", 8080, 80);
        assert_eq!(client_address(&remote, None), None);
    }

    #[test]
    fn only_running_local_web_forwards_offer_a_browser_url() {
        let https = rule(TunnelKind::Local, "127.0.0.1", 8443, 443);
        assert_eq!(
            browser_url(&https, None).as_deref(),
            Some("https://127.0.0.1:8443")
        );
        let http = rule(TunnelKind::Local, "127.0.0.1", 3000, 3000);
        assert_eq!(
            browser_url(&http, Some(3100)).as_deref(),
            Some("http://127.0.0.1:3100")
        );
        let ssh = rule(TunnelKind::Local, "127.0.0.1", 2222, 22);
        assert_eq!(browser_url(&ssh, None), None);
        let socks = rule(TunnelKind::Dynamic, "127.0.0.1", 1080, 80);
        assert_eq!(browser_url(&socks, None), None);
    }
}
