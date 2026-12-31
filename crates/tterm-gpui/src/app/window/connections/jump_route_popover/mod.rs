//! The interactive jump-host route popover anchored below the SSH header.
//!
//! Clicking the jump-host route badge opens this panel so the user can inspect
//! every hop in dialing order, open a direct SSH terminal or SFTP session to
//! any jump host for network troubleshooting or file staging, open SFTP on the
//! target, edit the saved profile, or copy ready-to-run `ssh -J`, `ssh -v -J`,
//! `scp -J`, `rsync` and `ProxyJump` commands.

mod body;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, Div, FontWeight, Hsla, MouseButton, Role,
    SharedString, Stateful, TestSupportExt as _, Window, div, px, relative, svg,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{PENCIL, ROUTE, WAYPOINTS, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::modal_shadow;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;

use crate::app::binding::jump_route::JumpHostRouteInfo;
use crate::app::window::Prototype;
use crate::app::window::connections::connection_header::{HeaderPalette, ROUTE_ID};

/// The backdrop that dismisses the popover on an outside click.
pub(in crate::app::window) const JUMP_ROUTE_BACKDROP_ID: &str = "jump-route-popover-backdrop";
/// The popover card itself.
pub(in crate::app::window) const JUMP_ROUTE_POPOVER_ID: &str = "jump-route-popover";
/// The close button in the popover header.
pub(in crate::app::window) const JUMP_ROUTE_CLOSE_ID: &str = "jump-route-popover-close";
/// The edit-profile button in the popover header.
pub(in crate::app::window) const JUMP_ROUTE_EDIT_ID: &str = "jump-route-popover-edit";
/// Prefix for each hop card's selector (`jump-route-popover-hop-{index}`).
pub(in crate::app::window) const JUMP_ROUTE_HOP_PREFIX: &str = "jump-route-popover-hop-";
/// Prefix for each hop's "Terminal" action button.
pub(in crate::app::window) const JUMP_ROUTE_HOP_TERMINAL_PREFIX: &str =
    "jump-route-popover-hop-terminal-";
/// Prefix for each hop's "SFTP" action button.
pub(in crate::app::window) const JUMP_ROUTE_HOP_SFTP_PREFIX: &str = "jump-route-popover-hop-sftp-";
/// Prefix for each hop's "Copy address" button.
pub(in crate::app::window) const JUMP_ROUTE_HOP_COPY_PREFIX: &str = "jump-route-popover-hop-copy-";
/// The target host card at the end of the route chain.
pub(in crate::app::window) const JUMP_ROUTE_TARGET_ID: &str = "jump-route-popover-target";
/// The target host's SFTP action button.
pub(in crate::app::window) const JUMP_ROUTE_TARGET_SFTP_ID: &str = "jump-route-popover-target-sftp";
/// The target host's copy-address button.
pub(in crate::app::window) const JUMP_ROUTE_TARGET_COPY_ID: &str = "jump-route-popover-target-copy";
/// Quick-copy button for the `ssh -J` command.
pub(in crate::app::window) const JUMP_ROUTE_COPY_SSH_ID: &str = "jump-route-popover-copy-ssh";
/// Quick-copy button for the verbose `ssh -v -J` command.
pub(in crate::app::window) const JUMP_ROUTE_COPY_SSH_DEBUG_ID: &str =
    "jump-route-popover-copy-ssh-debug";
/// Quick-copy button for the `scp -J` template.
pub(in crate::app::window) const JUMP_ROUTE_COPY_SCP_ID: &str = "jump-route-popover-copy-scp";
/// Quick-copy button for the `rsync` template.
pub(in crate::app::window) const JUMP_ROUTE_COPY_RSYNC_ID: &str = "jump-route-popover-copy-rsync";
/// Quick-copy button for the `ProxyJump` hop list.
pub(in crate::app::window) const JUMP_ROUTE_COPY_PROXY_JUMP_ID: &str =
    "jump-route-popover-copy-proxy-jump";

const POPOVER_WIDTH: f32 = 396.0;
const POPOVER_BODY_MAX_HEIGHT: f32 = 420.0;

impl Prototype {
    /// The interactive jump-route trigger button in the SSH connection header.
    ///
    /// Hovering previews the full dialing chain; clicking toggles the route
    /// popover anchored below the header.
    pub(in crate::app::window) fn jump_route_header_button(
        &self,
        tab_id: usize,
        connection: &PtyConnectionOptions,
        palette: HeaderPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let jumps = connection.jump_hosts.len();
        let route_label: SharedString = self
            .jump_popover_text_with(cx, keys::sftp::SESSION_JUMP_ROUTE, Some(jumps), &[])
            .into();
        let route_tooltip: SharedString = JumpHostRouteInfo::from_options(connection)
            .map(|route| format!("{route_label} · {}", route.route_chain_summary()))
            .unwrap_or_else(|| route_label.to_string())
            .into();
        let active = self.jump_route_popover_open_for(tab_id);
        let primary = palette.primary;
        let (icon_color, text_color): (Hsla, Hsla) = if active {
            (primary, primary)
        } else {
            (palette.muted, palette.muted)
        };
        let button = div()
            .id(ROUTE_ID)
            .debug_selector(|| ROUTE_ID.to_string())
            .group(ROUTE_ID)
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(22.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(route_label)
            .hover(move |style| {
                style
                    .bg(palette.action_hover)
                    .border_color(palette.action_hover_border)
                    .text_color(palette.foreground)
            })
            .tooltip(move |window, cx| Tooltip::new(route_tooltip.clone()).build(window, cx))
            .action_glyph(
                svg()
                    .data(ROUTE)
                    .size(px(13.0))
                    .text_color(icon_color)
                    .group_hover(ROUTE_ID, move |style| style.text_color(palette.foreground)),
                ROUTE,
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(text_color)
                    .group_hover(ROUTE_ID, move |style| style.text_color(palette.foreground))
                    .child(format!("{jumps}")),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.toggle_jump_route_popover(tab_id, window, cx);
            }));
        let button = if active {
            button
                .bg(primary.alpha(0.12))
                .border_color(primary.alpha(0.32))
        } else {
            button.border_color(primary.alpha(0.0))
        };
        button.test_support().into_any_element()
    }

    /// Whether `tab_id` currently shows its jump-host route popover.
    pub(in crate::app::window) fn jump_route_popover_open_for(&self, tab_id: usize) -> bool {
        self.jump_route_popover_tab == Some(tab_id) && self.tabs.active_id() == tab_id
    }

    /// Opens or closes the jump-host route popover for `tab_id`.
    pub(in crate::app::window) fn toggle_jump_route_popover(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_pane(tab_id, window, cx);
        if self.jump_route_popover_tab == Some(tab_id) {
            self.jump_route_popover_tab = None;
        } else {
            self.jump_route_popover_tab = Some(tab_id);
        }
        cx.notify();
    }

    /// Closes the jump-host route popover if one is open, without changing focus.
    pub(in crate::app::window) fn close_jump_route_popover(&mut self, cx: &mut Context<Self>) {
        if self.jump_route_popover_tab.take().is_some() {
            cx.notify();
        }
    }

    /// Closes an open jump-host route popover and returns focus to the active
    /// pane. Returns whether a popover was open.
    pub(in crate::app::window) fn dismiss_jump_route_popover(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.jump_route_popover_tab.take().is_none() {
            return false;
        }
        self.focus_active_pane(window, cx);
        cx.notify();
        true
    }

    /// The floating jump-host route popover inside `tab_id`'s pane surface,
    /// when open for this active SSH tab.
    pub(in crate::app::window) fn jump_route_popover_overlay(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.jump_route_popover_open_for(tab_id) {
            return None;
        }
        let tab = self.tabs.get(tab_id)?;
        if !self.connection_header_pinned(tab) {
            return None;
        }
        let binding = tab.binding.as_ref().filter(|binding| binding.is_ssh())?;
        let connection = binding.sftp_connection()?;
        let route = binding
            .jump_host_route()
            .or_else(|| JumpHostRouteInfo::from_options(&connection))?;
        if route.jump_hosts.is_empty() {
            return None;
        }
        let latency = binding
            .scoped_state()
            .connection_progress()
            .and_then(|progress| progress.network_latency_ms);
        let card = self.render_jump_route_card(tab_id, &connection, &route, latency, cx);
        Some(
            div()
                .id(JUMP_ROUTE_BACKDROP_ID)
                .debug_selector(|| JUMP_ROUTE_BACKDROP_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.dismiss_jump_route_popover(window, cx);
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn render_jump_route_card(
        &self,
        tab_id: usize,
        connection: &PtyConnectionOptions,
        route: &JumpHostRouteInfo,
        latency: Option<u64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.ui.theme;
        let colors = theme.colors;
        let header = self.render_jump_route_header(connection, route.jump_hosts.len(), cx);
        let body = div()
            .id("jump-route-popover-body")
            .flex()
            .flex_col()
            .gap(px(10.0))
            .max_h(px(POPOVER_BODY_MAX_HEIGHT))
            .p(px(12.0))
            .child(self.render_jump_route_topology(tab_id, connection, route, latency, cx))
            .child(self.render_jump_route_commands(route, cx));

        div()
            .id(JUMP_ROUTE_POPOVER_ID)
            .debug_selector(|| JUMP_ROUTE_POPOVER_ID.to_string())
            .role(Role::Dialog)
            .aria_label(self.jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_TITLE))
            .absolute()
            .top(px(4.0))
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
                "jump-route-popover-scroll",
                body,
            ))
            .test_support()
            .into_any_element()
    }

    fn render_jump_route_header(
        &self,
        connection: &PtyConnectionOptions,
        hop_count: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let title: SharedString = self
            .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_TITLE)
            .into();
        let count_badge: SharedString = self
            .jump_popover_text_with(cx, keys::sftp::SESSION_JUMP_COUNT, Some(hop_count), &[])
            .into();
        let close_label: SharedString = self.jump_popover_text(cx, keys::COMMON_CLOSE).into();
        let close_tooltip = close_label.clone();

        let profile_id = connection
            .profile_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
            .map(str::to_owned);
        let edit_button = profile_id.map(|id| {
            let label: SharedString = self
                .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_EDIT)
                .into();
            let tooltip: SharedString = self
                .jump_popover_text(cx, keys::sftp::SESSION_JUMP_ROUTE_EDIT_HINT)
                .into();
            self.popover_mini_button(JUMP_ROUTE_EDIT_ID, PENCIL, Some(label), tooltip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_jump_route_popover(cx);
                    this.open_saved_connections(window, cx);
                    this.ui
                        .saved_connections
                        .update(cx, |saved_connections, cx| {
                            saved_connections.open_edit_profile_by_id(id.clone(), window, cx);
                        });
                }))
        });

        let close_button = self
            .popover_mini_button(JUMP_ROUTE_CLOSE_ID, X, None, close_tooltip)
            .aria_label(close_label)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.dismiss_jump_route_popover(window, cx);
            }));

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
                    .min_w_0()
                    .child(icon(WAYPOINTS, hsla(colors.primary, 1.0), 14.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(hsla(colors.muted, 1.0))
                            .text_size(px(10.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(count_badge),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .children(edit_button)
                    .child(close_button),
            )
    }

    pub(super) fn popover_mini_button(
        &self,
        id: impl Into<String>,
        icon_data: &'static [u8],
        label: Option<SharedString>,
        tooltip: SharedString,
    ) -> Stateful<Div> {
        let colors = self.ui.theme.colors;
        let id = id.into();
        let selector = id.clone();
        let aria = label.clone().unwrap_or_else(|| tooltip.clone());
        let mut button = div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(22.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .bg(hsla(colors.background, 0.5))
            .text_size(px(11.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.popover_foreground, 0.9))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(aria)
            .hover(move |style| {
                style
                    .bg(hsla(colors.accent, 1.0))
                    .text_color(hsla(colors.accent_foreground, 1.0))
                    .border_color(hsla(colors.border, 1.0))
            })
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .action_icon(icon_data, hsla(colors.popover_foreground, 0.85), 12.0);
        if let Some(label) = label {
            button = button.child(label);
        }
        button
    }

    pub(super) fn copy_jump_route_text(
        &mut self,
        label: String,
        value: String,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        let title = self.jump_popover_text_with(
            cx,
            keys::sftp::SESSION_JUMP_ROUTE_COPIED,
            None,
            &[("label", ArgumentValue::Text(&label))],
        );
        self.push_toast(ToastVariant::Default, title, Some(value), cx);
    }

    pub(super) fn jump_popover_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a jump route popover label: {error}");
            key.as_str().to_string()
        })
    }

    pub(super) fn jump_popover_text_with(
        &self,
        cx: &App,
        key: TranslationKey,
        count: Option<usize>,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        let mut request = TranslationRequest::new(key).arguments(arguments);
        if let Some(count) = count {
            request = request.count(count as f64);
        }
        self.ui
            .locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a jump route popover label: {error}");
                key.as_str().to_string()
            })
    }
}
