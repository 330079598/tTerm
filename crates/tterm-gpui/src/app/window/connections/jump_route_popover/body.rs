//! Topology cards (each jump hop plus the target) and quick-copy commands
//! inside the jump-host route popover.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, SharedString, TestSupportExt as _, div, px};
use tterm_core::connections::quick_connect::JumpHostConnection;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::ssh::key_vault::is_vault_key_path;
use tterm_ui::components::icons::{ARROW_DOWN, COPY, FOLDER_OPEN, GLOBE, TARGET, TERMINAL, icon};
use tterm_ui::tokens::gpui::hsla;

use super::{
    JUMP_ROUTE_COPY_PROXY_JUMP_ID, JUMP_ROUTE_COPY_RSYNC_ID, JUMP_ROUTE_COPY_SCP_ID,
    JUMP_ROUTE_COPY_SSH_DEBUG_ID, JUMP_ROUTE_COPY_SSH_ID, JUMP_ROUTE_HOP_COPY_PREFIX,
    JUMP_ROUTE_HOP_PREFIX, JUMP_ROUTE_HOP_SFTP_PREFIX, JUMP_ROUTE_HOP_TERMINAL_PREFIX,
    JUMP_ROUTE_TARGET_COPY_ID, JUMP_ROUTE_TARGET_ID, JUMP_ROUTE_TARGET_SFTP_ID,
};
use crate::app::binding::jump_route::{JumpHostRouteInfo, hop_connection_options, hop_endpoint};
use crate::app::window::Prototype;

struct CommandChipSpec {
    id: &'static str,
    label_key: TranslationKey,
    value: String,
}

impl Prototype {
    /// Renders the dialing chain: every jump hop card in order, connected by
    /// arrows down to the target host card.
    pub(super) fn render_jump_route_topology(
        &self,
        tab_id: usize,
        connection: &PtyConnectionOptions,
        route: &JumpHostRouteInfo,
        latency: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let mut list = div().flex().flex_col().gap(px(4.0)).w_full().min_w_0();
        for (index, hop) in route.jump_hosts.iter().enumerate() {
            list = list.child(self.render_hop_card(connection, index, hop, cx));
            list = list.child(div().flex().justify_center().py(px(1.0)).child(icon(
                ARROW_DOWN,
                hsla(colors.muted_foreground, 0.7),
                11.0,
            )));
        }
        list.child(self.render_target_card(tab_id, route, latency, cx))
    }

    fn render_hop_card(
        &self,
        source: &PtyConnectionOptions,
        index: usize,
        hop: &JumpHostConnection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.ui.theme.colors;
        let hop_number = [("index", ArgumentValue::Number((index + 1) as f64))];
        let hop_badge: SharedString = self
            .jump_popover_text_with(cx, keys::JUMP_HOST_INFO_HOP, None, &hop_number)
            .into();
        let auth_label: SharedString = self.jump_popover_text(cx, hop_auth_method_key(hop)).into();
        let endpoint = hop_endpoint(hop);
        let actions = self.render_hop_actions(source, index, &hop_badge, &endpoint, cx);

        let card_id = format!("{JUMP_ROUTE_HOP_PREFIX}{index}");
        let card_selector = card_id.clone();
        let mut card = div()
            .id(card_id)
            .debug_selector(move || card_selector.clone())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.muted, 0.35))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(hsla(colors.primary, 0.14))
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight(600.0))
                                    .text_color(hsla(colors.primary, 1.0))
                                    .child(hop_badge),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(auth_label),
                            ),
                    )
                    .child(actions),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .child(endpoint),
            );

        if hop.auth_method == "key"
            && let Some(path) = &hop.private_key_path
        {
            let shown = if is_vault_key_path(path) {
                self.jump_popover_text(cx, keys::KEY_VAULT_FROM_VAULT)
            } else {
                path.clone()
            };
            let key_label = self.jump_popover_text(cx, keys::JUMP_HOST_INFO_PRIVATE_KEY);
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(format!("{key_label}: {shown}")),
            );
        }
        card.test_support().into_any_element()
    }

    fn render_hop_actions(
        &self,
        source: &PtyConnectionOptions,
        index: usize,
        hop_badge: &SharedString,
        endpoint: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let terminal_label: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_TERMINAL)
            .into();
        let terminal_hint: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_OPEN_HOP_TERMINAL_HINT)
            .into();
        let sftp_label: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_SFTP)
            .into();
        let sftp_hint: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_OPEN_HOP_SFTP_HINT)
            .into();
        let copy_hint: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_COPY_HOST)
            .into();

        let mut actions = div().flex_none().flex().items_center().gap(px(4.0));
        if let Some(options) = hop_connection_options(source, index) {
            let term_id = format!("{JUMP_ROUTE_HOP_TERMINAL_PREFIX}{index}");
            let term_options = options.clone();
            actions = actions.child(
                self.popover_mini_button(term_id, TERMINAL, Some(terminal_label), terminal_hint)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_jump_route_popover(cx);
                        this.open_ssh_connection(term_options.clone(), false, window, cx);
                    })),
            );
            let sftp_id = format!("{JUMP_ROUTE_HOP_SFTP_PREFIX}{index}");
            actions = actions.child(
                self.popover_mini_button(sftp_id, FOLDER_OPEN, Some(sftp_label), sftp_hint)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_jump_route_popover(cx);
                        this.open_ssh_connection(options.clone(), true, window, cx);
                    })),
            );
        }
        let copy_id = format!("{JUMP_ROUTE_HOP_COPY_PREFIX}{index}");
        let copied_endpoint = endpoint.to_string();
        let copied_label = hop_badge.to_string();
        actions.child(
            self.popover_mini_button(copy_id, COPY, None, copy_hint)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.copy_jump_route_text(copied_label.clone(), copied_endpoint.clone(), cx);
                })),
        )
    }

    fn render_target_card(
        &self,
        tab_id: usize,
        route: &JumpHostRouteInfo,
        latency: Option<u64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.ui.theme.colors;
        let target_badge: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_TARGET)
            .into();
        let endpoint = route.target_label();
        let latency_label = latency.map(|ms| {
            self.jump_popover_text_with(
                cx,
                keys::sftp::SESSION_NETWORK_LATENCY,
                None,
                &[("latency", ArgumentValue::Number(ms as f64))],
            )
        });
        let sftp_label: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_SFTP)
            .into();
        let sftp_hint: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_CURRENT_SFTP_HINT)
            .into();
        let copy_hint: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_COPY_HOST)
            .into();
        let copied_endpoint = endpoint.clone();
        let copied_label = target_badge.to_string();

        let actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(
                self.popover_mini_button(
                    JUMP_ROUTE_TARGET_SFTP_ID,
                    GLOBE,
                    Some(sftp_label),
                    sftp_hint,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_jump_route_popover(cx);
                    this.focus_pane(tab_id, window, cx);
                    if !this.sftp_drawer_open(cx) {
                        this.toggle_active_sftp(window, cx);
                    }
                })),
            )
            .child(
                self.popover_mini_button(JUMP_ROUTE_TARGET_COPY_ID, COPY, None, copy_hint)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy_jump_route_text(
                            copied_label.clone(),
                            copied_endpoint.clone(),
                            cx,
                        );
                    })),
            );

        div()
            .id(JUMP_ROUTE_TARGET_ID)
            .debug_selector(|| JUMP_ROUTE_TARGET_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .w_full()
            .min_w_0()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.primary, 0.35))
            .bg(hsla(colors.primary, 0.06))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(icon(TARGET, hsla(colors.primary, 1.0), 12.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight(600.0))
                                    .text_color(hsla(colors.primary, 1.0))
                                    .child(target_badge),
                            )
                            .children(latency_label.map(|text| {
                                div()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(text)
                            })),
                    )
                    .child(actions),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .child(endpoint),
            )
            .test_support()
            .into_any_element()
    }

    /// Renders the SSH command preview and one-click copy chips for debugging
    /// (`ssh -v -J`) and staging/transferring files (`scp -J`, `rsync`,
    /// `ProxyJump`).
    pub(super) fn render_jump_route_commands(
        &self,
        route: &JumpHostRouteInfo,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let heading: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_COMMANDS)
            .into();
        let ssh_command = route.ssh_command();
        let chips = [
            CommandChipSpec {
                id: JUMP_ROUTE_COPY_SSH_ID,
                label_key: keys::sftp::SESSION_JUMP_ROUTE_COPY_SSH,
                value: ssh_command.clone(),
            },
            CommandChipSpec {
                id: JUMP_ROUTE_COPY_SSH_DEBUG_ID,
                label_key: keys::sftp::SESSION_JUMP_ROUTE_COPY_SSH_DEBUG,
                value: route.ssh_debug_command(),
            },
            CommandChipSpec {
                id: JUMP_ROUTE_COPY_SCP_ID,
                label_key: keys::sftp::SESSION_JUMP_ROUTE_COPY_SCP,
                value: route.scp_command(),
            },
            CommandChipSpec {
                id: JUMP_ROUTE_COPY_RSYNC_ID,
                label_key: keys::sftp::SESSION_JUMP_ROUTE_COPY_RSYNC,
                value: route.rsync_command(),
            },
            CommandChipSpec {
                id: JUMP_ROUTE_COPY_PROXY_JUMP_ID,
                label_key: keys::sftp::SESSION_JUMP_ROUTE_COPY_PROXY_JUMP,
                value: route.proxy_jump(),
            },
        ];

        let mut chip_row = div().flex().flex_wrap().gap(px(6.0)).w_full();
        for chip in chips {
            let label = self.jump_popover_text(cx, chip.label_key);
            let tooltip: SharedString = chip.value.clone().into();
            let copied_label = label.clone();
            let copied_value = chip.value;
            chip_row = chip_row.child(
                self.popover_mini_button(chip.id, COPY, Some(label.into()), tooltip)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy_jump_route_text(copied_label.clone(), copied_value.clone(), cx);
                    })),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(heading),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(hsla(colors.muted, 0.5))
                    .font_family("monospace")
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .whitespace_normal()
                    .child(ssh_command),
            )
            .child(chip_row)
    }
}

fn hop_auth_method_key(hop: &JumpHostConnection) -> TranslationKey {
    match hop.auth_method.as_str() {
        "key" => keys::JUMP_HOST_INFO_KEY_AUTH,
        "agent" => keys::JUMP_HOST_INFO_AGENT_AUTH,
        "interactive" => keys::JUMP_HOST_INFO_INTERACTIVE_AUTH,
        "auto" => keys::JUMP_HOST_INFO_AUTO_AUTH,
        _ => keys::JUMP_HOST_INFO_PASSWORD_AUTH,
    }
}
