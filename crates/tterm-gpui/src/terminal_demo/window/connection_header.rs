//! The SSH connection header above a pane, ported from `ConnectionHeader.tsx`.
//!
//! The WebView draws a pinnable strip over an SSH pane: a state dot, the
//! protocol, the connection's name, its state and its details, then the
//! actions that reconnect the session, toggle the SFTP drawer and unpin the
//! strip. The strip's own background closes an open drawer and returns the
//! keyboard to the terminal, `useSftpDrawerToggle.ts` does the same, and an
//! unpinned strip leaves a floating chip at the pane's top right.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful, div, px};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};
use tterm_ui::components::icons::{GLOBE, PIN, PIN_OFF, ROTATE_CCW, ROUTE, icon};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::super::binding::TabBinding;
use super::super::binding::scoped::ConnectionState;
use super::super::clipboard::{PasteController, view_gate};
use super::super::keymap::route_keymap;
use super::agent_resume::controller::{AttachOptions, Controller};
use super::context_menu::view_handler;
use super::link_open;
use super::{INITIAL_CELL, INITIAL_GRID, Prototype, WindowTab};

/// The pinned strip's root, whose background closes an open drawer.
pub(super) const HEADER_ID: &str = "connection-header";
/// The action that toggles the pane's SFTP drawer.
pub(super) const SFTP_BUTTON_ID: &str = "connection-header-sftp-button";
/// The action that starts a fresh session generation.
pub(super) const RECONNECT_ID: &str = "connection-header-reconnect";
/// The action that unpins the strip.
pub(super) const UNPIN_ID: &str = "connection-header-unpin";
/// The badge that counts the jump hosts of the route.
pub(super) const ROUTE_ID: &str = "connection-header-route";
/// The chip an unpinned strip leaves at the pane's top right.
pub(super) const RESTORE_ID: &str = "connection-header-restore";

/// The strip's height, which React sets with `min-height: 28px`.
const HEADER_HEIGHT: f32 = 28.0;
/// The height of one action's hit area.
const ACTION_HEIGHT: f32 = 22.0;
/// The size Lucide draws an action's icon at.
const ACTION_ICON_SIZE: f32 = 14.0;

impl Prototype {
    /// Whether `tab` shows its SSH header. A tab that never chose stays
    /// pinned, as `connectionHeaderPinned ?? true` does in the WebView.
    pub(super) fn connection_header_pinned(&self, tab: &WindowTab) -> bool {
        tab.saved.connection_header_pinned.unwrap_or(true)
    }

    /// The pinned SSH strip above a pane, or `None` on a local tab, an
    /// unpinned SSH tab and a split pane without an SSH session.
    pub(super) fn connection_header(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        let binding = tab.binding.as_ref().filter(|binding| binding.is_ssh())?;
        if !self.connection_header_pinned(tab) {
            return None;
        }
        let connection = binding.sftp_connection()?;
        Some(self.render_connection_header(tab_id, binding, &connection, cx))
    }

    /// The floating chip an unpinned SSH header leaves behind, which pins the
    /// strip again when it is clicked.
    pub(super) fn connection_header_restore(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        tab.binding.as_ref().filter(|binding| binding.is_ssh())?;
        if self.connection_header_pinned(tab) {
            return None;
        }
        let colors = self.ui.theme.colors;
        let label: SharedString = self
            .header_text(cx, keys::sftp::SESSION_CONNECTION_INFO)
            .into();
        Some(
            div()
                .id(RESTORE_ID)
                .debug_selector(|| RESTORE_ID.to_string())
                .absolute()
                .top(px(10.0))
                .right(px(12.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded_full()
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.background, 0.88))
                .text_size(px(12.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .hover(move |chip| {
                    chip.bg(hsla(colors.background, 1.0))
                        .text_color(hsla(colors.foreground, 1.0))
                })
                .child(icon(PIN, hsla(colors.muted_foreground, 1.0), 14.0))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    set_connection_header_pinned(this, tab_id, true);
                    cx.notify();
                })),
        )
    }

    /// The whole strip: the connection's state and details on the left, the
    /// actions on the right.
    fn render_connection_header(
        &self,
        tab_id: usize,
        binding: &Rc<TabBinding>,
        connection: &PtyConnectionOptions,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.ui.theme.colors;
        let scoped = binding.scoped_state();
        let state = scoped.connection_state();
        let latency = scoped
            .connection_progress()
            .and_then(|progress| progress.network_latency_ms);
        div()
            .id(HEADER_ID)
            .debug_selector(|| HEADER_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(HEADER_HEIGHT))
            .px(px(12.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.5))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The actions stop their own clicks, so this is the strip's
                // background: it closes an open drawer and gives the keyboard
                // back to the terminal, as `useSftpDrawerToggle` does.
                this.focus_pane(tab_id, window, cx);
                this.close_active_sftp(window, cx);
            }))
            .child(self.connection_summary(connection, state, latency, cx))
            .child(self.connection_actions(tab_id, connection, cx))
    }

    /// The state dot, the protocol label, the connection's name, its state and
    /// its details.
    fn connection_summary(
        &self,
        connection: &PtyConnectionOptions,
        state: ConnectionState,
        latency: Option<u64>,
        cx: &App,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let state_color = hsla(connection_state_color(state, colors), 1.0);
        let muted = hsla(colors.muted_foreground, 1.0);
        let state_label: SharedString = self.header_text(cx, connection_state_key(state)).into();
        let host = connection
            .host
            .as_deref()
            .filter(|host| !host.is_empty())
            .unwrap_or_default();
        let primary = match connection
            .username
            .as_deref()
            .filter(|user| !user.is_empty())
        {
            Some(user) => format!("{user}@{host}"),
            None => host.to_string(),
        };
        let mut row = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(10.0))
                    .rounded_full()
                    .child(div().size(px(7.0)).rounded_full().bg(state_color)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(muted)
                    .child("SSH"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(SharedString::from(primary)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(state_color)
                    .child(state_label),
            );
        for (index, detail) in self
            .connection_details(connection, latency, cx)
            .into_iter()
            .enumerate()
        {
            if index > 0 {
                // React draws a 3px dot before every detail after the first
                // one with the neighbouring item's `::before`.
                row = row.child(div().flex_none().size(px(3.0)).rounded_full().bg(muted));
            }
            row = row.child(
                div()
                    .flex_none()
                    .max_w(px(160.0))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(muted)
                    .child(detail),
            );
        }
        row
    }

    /// The profile name, the port, the jump count and the latency, in the
    /// order the WebView lists them.
    fn connection_details(
        &self,
        connection: &PtyConnectionOptions,
        latency: Option<u64>,
        cx: &App,
    ) -> Vec<String> {
        let mut details = Vec::new();
        if let Some(name) = connection
            .profile_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            details.push(name.to_string());
        }
        if let Some(port) = connection.port {
            details.push(format!(":{port}"));
        }
        let jumps = connection.jump_hosts.len();
        if jumps > 0 {
            details.push(self.header_text_with(
                cx,
                keys::sftp::SESSION_JUMP_COUNT,
                Some(jumps),
                &[("count", ArgumentValue::Number(jumps as f64))],
            ));
        }
        if let Some(latency) = latency {
            details.push(self.header_text_with(
                cx,
                keys::sftp::SESSION_NETWORK_LATENCY,
                None,
                &[("latency", ArgumentValue::Number(latency as f64))],
            ));
        }
        details
    }

    /// The jump route badge and the three actions at the strip's right end.
    fn connection_actions(
        &self,
        tab_id: usize,
        connection: &PtyConnectionOptions,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let jumps = connection.jump_hosts.len();
        let mut actions = div().flex_none().flex().items_center().gap(px(2.0));
        if jumps > 0 {
            let route_label: SharedString = self
                .header_text_with(
                    cx,
                    keys::sftp::SESSION_JUMP_ROUTE,
                    Some(jumps),
                    &[("count", ArgumentValue::Number(jumps as f64))],
                )
                .into();
            actions = actions.child(
                div()
                    .id(ROUTE_ID)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .h(px(ACTION_HEIGHT))
                    .px(px(5.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .aria_label(route_label)
                    .child(icon(ROUTE, hsla(colors.muted_foreground, 1.0), 13.0))
                    .child(format!("{jumps}")),
            );
        }
        let reconnect_label = self.header_text(cx, keys::sftp::SESSION_RECONNECT);
        actions = actions.child(
            self.connection_action(RECONNECT_ID, &reconnect_label, ROTATE_CCW, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.reconnect_tab(tab_id, cx);
                })),
        );
        let sftp_open = self.sftp_drawer_open_for(tab_id, cx);
        let sftp_label = self.header_text(cx, keys::sftp::TITLE);
        actions = actions.child(
            self.connection_action(SFTP_BUTTON_ID, &sftp_label, GLOBE, sftp_open)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_pane(tab_id, window, cx);
                    this.toggle_active_sftp(window, cx);
                })),
        );
        let unpin_label = self.header_text(cx, keys::sftp::SESSION_UNPIN);
        actions.child(
            self.connection_action(UNPIN_ID, &unpin_label, PIN_OFF, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    set_connection_header_pinned(this, tab_id, false);
                    cx.notify();
                })),
        )
    }

    /// One labelled action. The caller attaches the click handler, which must
    /// stop propagation so the strip's background does not hear it too.
    fn connection_action(
        &self,
        id: &'static str,
        label: &str,
        data: &'static [u8],
        active: bool,
    ) -> Stateful<Div> {
        let colors = self.ui.theme.colors;
        let primary = hsla(colors.primary, 1.0);
        let label: SharedString = label.to_string().into();
        let (icon_color, text_color): (Hsla, Hsla) = if active {
            (primary, primary)
        } else {
            (
                hsla(colors.muted_foreground, 1.0),
                hsla(colors.muted_foreground, 1.0),
            )
        };
        let action = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(ACTION_HEIGHT))
            .px(px(6.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |action| action.bg(hsla(colors.muted, 1.0)))
            .child(icon(data, icon_color, ACTION_ICON_SIZE))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(text_color)
                    .child(label),
            );
        if active {
            action
                .bg(hsla(colors.primary, 0.12))
                .border_color(hsla(colors.primary, 0.32))
        } else {
            action.border_color(hsla(colors.primary, 0.0))
        }
    }

    /// Starts a fresh session generation for an SSH tab and swaps the pane's
    /// view onto it.
    ///
    /// The tab keeps its saved record, its card and its drawer; only the
    /// generation behind the view changes. The automatic retry policy stays
    /// with the core supervisor (P2-21); this is the explicit attempt the
    /// strip's Reconnect button starts.
    pub(super) fn reconnect_tab(&mut self, tab_id: usize, cx: &mut Context<Self>) {
        let Some(connection) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.sftp_connection())
        else {
            return;
        };
        let Some(palette) = self
            .tabs
            .get(tab_id)
            .map(|tab| self.factory.theme.palette_for_tab(&tab.saved))
        else {
            return;
        };
        let binding = self.factory.sessions.open_with_history(
            format!("gpui-{tab_id}"),
            connection,
            INITIAL_GRID,
            INITIAL_CELL,
            palette.clone(),
            None,
        );
        let Some(attachment) = binding.attach() else {
            // The new generation could not start. The pane keeps the view it
            // had, and the strip's state shows why the attempt failed.
            cx.notify();
            return;
        };
        let font = self.factory.shared_font(cx);
        let padding = self.factory.shared_padding(cx);
        let initial = self.factory.config.read(cx).config().clone();
        let session_nonce = attachment.session_nonce();
        let paste_controller = cx.new(|cx| {
            PasteController::new(
                cx,
                self.ui.locale.clone(),
                &initial,
                Rc::clone(&binding),
                session_nonce,
            )
        });
        let keymap_route = Rc::clone(&self.factory.keymap);
        let gate = view_gate(&paste_controller, &binding, session_nonce);
        let model = attachment.model();
        let title = attachment.title();
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return;
        };
        let context_menu = tab.context_menu.clone();
        let config = TerminalViewConfig {
            font,
            palette,
            padding,
            input: Some(Rc::new(attachment.input())),
            resize: Some(Rc::new(attachment.resizer())),
            keyboard: self.factory.keyboard,
            keymap: Some(Rc::new(move |event| route_keymap(&keymap_route, event))),
            paste_gate: Some(gate),
            copy_on_select: initial.copy_on_select,
            right_click_paste: initial.right_click_paste,
            context_menu: context_menu.as_ref().map(|menu| view_handler(menu.clone())),
            link_open: Some(link_open::view_handler(&self.factory.link_opener)),
            link_open_hint: Some(link_open::hint(self.ui.locale.read(cx))),
            ..TerminalViewConfig::default()
        };
        let view = cx.new(|cx| TerminalView::new(cx, model, config));
        tab.view = view;
        tab.paste_controller = Some(paste_controller);
        tab.title = Arc::clone(&title);
        tab.program_title = RefCell::default();
        tab.binding = Some(Rc::clone(&binding));
        tab.agent_resume_controller = binding.session().and_then(|session| {
            Controller::attach(
                cx.weak_entity(),
                AttachOptions {
                    tab: tab_id,
                    binding: Rc::clone(&binding),
                    session,
                    restored: tab.agent_resume.clone(),
                    may_resume: tab.may_resume_agent,
                    is_ssh: true,
                    local_shell: None,
                    local_custom_path: None,
                    config: self.factory.config.clone(),
                },
                cx,
            )
        });
        let mut wake = attachment.subscribe();
        cx.spawn(async move |prototype, cx| {
            while wake.changed().await {
                wake.acknowledge();
                let updated = prototype.update(cx, |prototype, cx| {
                    if prototype.visible_ids().contains(&tab_id)
                        && let Some(tab) = prototype.tabs.get(tab_id)
                    {
                        tab.view.update(cx, |view, cx| view.notify_output(cx));
                    }
                    if title.lock().is_ok_and(|title| title.is_some()) {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Translates one label of the strip, falling back to its catalogue key.
    fn header_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a connection header label: {error}");
            key.as_str().to_string()
        })
    }

    /// Translates one label of the strip with a plural count and arguments.
    fn header_text_with(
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
                eprintln!("tterm-gpui: failed to translate a connection header label: {error}");
                key.as_str().to_string()
            })
    }
}

/// Pins or unpins the strip of `tab_id` on its saved record.
fn set_connection_header_pinned(prototype: &mut Prototype, tab_id: usize, pinned: bool) {
    if let Some(tab) = prototype.tabs.get_mut(tab_id) {
        tab.saved.set_connection_header_pinned(Some(pinned));
    }
}

/// The catalogue key for one connection state.
fn connection_state_key(state: ConnectionState) -> TranslationKey {
    match state {
        ConnectionState::Connected => keys::sftp::SESSION_CONNECTED,
        ConnectionState::Connecting => keys::sftp::SESSION_CONNECTING,
        ConnectionState::Reconnecting => keys::sftp::SESSION_RECONNECTING,
        ConnectionState::Disconnected => keys::sftp::SESSION_DISCONNECTED,
        ConnectionState::Error => keys::sftp::SESSION_ERROR,
    }
}

/// The colour the WebView paints a connection state with.
fn connection_state_color(state: ConnectionState, colors: Colors) -> Hsl {
    match state {
        ConnectionState::Connected => colors.success,
        ConnectionState::Connecting | ConnectionState::Reconnecting => colors.warning,
        ConnectionState::Disconnected | ConnectionState::Error => colors.destructive,
    }
}
