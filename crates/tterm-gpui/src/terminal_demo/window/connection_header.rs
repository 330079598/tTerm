//! The SSH connection header above a pane, ported from `ConnectionHeader.tsx`.
//!
//! The WebView draws a pinnable strip over an SSH pane: a state dot, the
//! protocol, the connection's name, its state and its details, then the
//! actions that reconnect the session, toggle the SFTP drawer and unpin the
//! strip. The strip's own background closes an open drawer and returns the
//! keyboard to the terminal, `useSftpDrawerToggle.ts` does the same, and an
//! unpinned strip leaves a floating chip at the pane's top right.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful, div, px, svg};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_ui::components::icons::{ACTIVITY, GLOBE, PIN, PIN_OFF, ROTATE_CCW, ROUTE, icon};
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::super::binding::TabBinding;
use super::super::binding::scoped::ConnectionState;
use super::connection_progress::{connection_display, progress_label};
use super::generation::GenerationKind;
use super::{INITIAL_CELL, INITIAL_GRID, Prototype, WindowTab};

/// The pinned strip's root, whose background closes an open drawer.
pub(super) const HEADER_ID: &str = "connection-header";
/// The action that toggles the pane's SFTP drawer.
pub(super) const SFTP_BUTTON_ID: &str = "connection-header-sftp-button";
/// The action that shows or hides the pane's server monitor.
pub(super) const MONITOR_BUTTON_ID: &str = "connection-header-monitor-button";
/// The action that starts a fresh session generation.
pub(super) const RECONNECT_ID: &str = "connection-header-reconnect";
/// The action that unpins the strip.
pub(super) const UNPIN_ID: &str = "connection-header-unpin";
/// The badge that counts the jump hosts of the route.
pub(super) const ROUTE_ID: &str = "connection-header-route";
/// The chip an unpinned strip leaves at the pane's top right.
pub(super) const RESTORE_ID: &str = "connection-header-restore";
/// The progress label the strip shows while a connection opens.
pub(super) const PROGRESS_ID: &str = "connection-header-progress";
/// The spinner that stands in for the state dot while a connection opens.
pub(super) const SPINNER_ID: &str = "connection-header-spinner";
/// One static detail of a settled connection.
pub(super) const DETAIL_ID: &str = "connection-header-detail";

/// The strip's height, which React sets with `min-height: 28px`.
const HEADER_HEIGHT: f32 = 28.0;
/// The height of one action's hit area.
const ACTION_HEIGHT: f32 = 22.0;
/// The size Lucide draws an action's icon at.
const ACTION_ICON_SIZE: f32 = 14.0;

/// The connection and generation kind a Reconnect press opens for a tab.
///
/// A serial tab reopens its port with the HEX, timestamp and echo choices the
/// control bar last set; an SSH tab reopens the connection its drawer reused.
/// A local tab has nothing to reconnect, so it returns none.
pub(super) fn reconnect_plan(
    binding: &TabBinding,
) -> Option<(PtyConnectionOptions, GenerationKind)> {
    if binding.is_serial() {
        return binding
            .serial_connection()
            .map(|connection| (connection, GenerationKind::Serial));
    }
    binding
        .sftp_connection()
        .map(|connection| (connection, GenerationKind::Ssh))
}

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
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .hover(move |chip| {
                    chip.bg(hsla(colors.background, 1.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .border_color(hsla(colors.muted_foreground, 0.45))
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
        let scoped = binding.scoped_state();
        let summary = ConnectionSummary {
            tab_id,
            connection,
            state: scoped.connection_state(),
            progress: scoped.connection_progress(),
        };
        div()
            .id(HEADER_ID)
            .debug_selector(|| HEADER_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            // `TerminalShell.css` gives the strip a transparent background, no
            // bottom border and a 28 px minimum height, inset 12 px left and
            // 10 px right.
            .min_h(px(HEADER_HEIGHT))
            .pl(px(12.0))
            .pr(px(10.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The actions stop their own clicks, so this is the strip's
                // background: it closes an open drawer and gives the keyboard
                // back to the terminal, as `useSftpDrawerToggle` does.
                this.focus_pane(tab_id, window, cx);
                this.close_active_sftp(window, cx);
            }))
            .child(self.connection_summary(summary, cx))
            .child(self.connection_actions(tab_id, connection, cx))
    }

    /// The state mark and the connection's text: its protocol, address and
    /// state, then its details or the progress label while the connection
    /// opens.
    fn connection_summary(&self, summary: ConnectionSummary<'_>, cx: &App) -> Div {
        let ConnectionSummary {
            tab_id,
            connection,
            state,
            progress,
        } = summary;
        let colors = self.ui.theme.colors;
        let state_color = hsla(connection_state_color(state, colors), 1.0);
        let muted = hsla(colors.muted_foreground, 1.0);
        // React draws the separator with the neighbour's `::before` in the
        // muted foreground at 55 %.
        let separator = hsla(colors.muted_foreground, 0.55);
        let state_label: SharedString = self.header_text(cx, connection_state_key(state)).into();
        let state_mark = self.connection_state_mark(tab_id, state, state_color, &state_label, cx);
        let latency = progress.and_then(|progress| progress.network_latency_ms);
        let primary: SharedString = connection_display(self.ui.locale.read(cx), connection).into();
        let primary_row = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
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
                    .child(primary),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(state_color)
                    .child(state_label),
            );
        // The WebView replaces the details with the progress label while a
        // connection opens, because the phase is the only news then.
        let progress_text = progress
            .filter(|_| {
                matches!(
                    state,
                    ConnectionState::Connecting | ConnectionState::Reconnecting
                )
            })
            .map(|progress| progress_label(self.ui.locale.read(cx), progress));
        let details = match &progress_text {
            Some(label) => vec![label.clone()],
            None => self.connection_details(connection, latency, cx),
        };
        let mut secondary_row = div().flex().items_center().min_w_0().gap(px(6.0));
        for (index, detail) in details.into_iter().enumerate() {
            if index > 0 {
                // React draws a 3 px dot before every detail after the first.
                secondary_row = secondary_row
                    .child(div().flex_none().size(px(3.0)).rounded_full().bg(separator));
            }
            let showing_progress = progress_text.is_some();
            let selector = if showing_progress {
                format!("{PROGRESS_ID}-{tab_id}")
            } else {
                format!("{DETAIL_ID}-{tab_id}-{index}")
            };
            let label = detail.clone();
            // A progress label may be a whole sentence, while a settled
            // detail is a short fact.
            let max_width = if showing_progress { 460.0 } else { 160.0 };
            secondary_row = secondary_row.child(
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector.clone())
                    .aria_label(label)
                    .flex_none()
                    .max_w(px(max_width))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(muted)
                    .child(detail),
            );
        }
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(8.0))
            .child(state_mark)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(primary_row)
                    .child(secondary_row),
            )
    }

    /// The 7 px dot of a settled connection, or the working spinner while a
    /// connection opens or retries.
    ///
    /// The spinner follows the agent indicator's animation, as the WebView's
    /// loading spinners do, so one setting decides how work looks everywhere.
    fn connection_state_mark(
        &self,
        tab_id: usize,
        state: ConnectionState,
        color: Hsla,
        label: &str,
        cx: &App,
    ) -> Stateful<Div> {
        let working = self
            .factory
            .config
            .read(cx)
            .config()
            .tab_agent_indicator
            .working
            .as_str();
        let opening = matches!(
            state,
            ConnectionState::Connecting | ConnectionState::Reconnecting
        );
        let tooltip = label.to_string();
        let mark = div()
            .id(("connection-state-mark", tab_id))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(10.0))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
        if opening {
            return mark
                .debug_selector(move || format!("{SPINNER_ID}-{tab_id}"))
                .child(spinner(
                    (SPINNER_ID, tab_id),
                    WorkingStyle::from_id(working),
                    10.0,
                    color,
                ));
        }
        mark.rounded_full()
            .child(div().size(px(7.0)).rounded_full().bg(color))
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

    /// The jump route badge and the actions at the strip's right end.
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
            let route_tooltip = route_label.clone();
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
                    .tooltip(move |window, cx| {
                        Tooltip::new(route_tooltip.clone()).build(window, cx)
                    })
                    .child(icon(ROUTE, hsla(colors.muted_foreground, 1.0), 13.0))
                    .child(format!("{jumps}")),
            );
        }
        let reconnect_label = self.header_text(cx, keys::sftp::SESSION_RECONNECT);
        actions = actions.child(
            self.connection_action(RECONNECT_ID, &reconnect_label, None, ROTATE_CCW, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.reconnect_tab(tab_id, cx);
                })),
        );
        let sftp_label = self.header_text(cx, keys::sftp::TITLE);
        let sftp_hint = self.shortcut_hint(&sftp_label, KeymapActionId::SftpToggle);
        actions = actions.child(
            // React never marks SFTP as active: the drawer covers the pane,
            // and Monitor is the only action that keeps a pressed look.
            self.connection_action(SFTP_BUTTON_ID, &sftp_label, Some(sftp_hint), GLOBE, false)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_pane(tab_id, window, cx);
                    this.toggle_active_sftp(window, cx);
                })),
        );
        // Only a tab that owns a monitor can show it; the button is the same
        // toggle the WebView's header offers between SFTP and Unpin.
        if let Some(monitor_visible) = self.server_monitor_visible(tab_id, cx) {
            let key = if monitor_visible {
                keys::sftp::SESSION_HIDE_MONITOR
            } else {
                keys::sftp::SESSION_SHOW_MONITOR
            };
            let monitor_label = self.header_text(cx, key);
            actions = actions.child(
                self.connection_action(
                    MONITOR_BUTTON_ID,
                    &monitor_label,
                    None,
                    ACTIVITY,
                    monitor_visible,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_server_monitor(tab_id, cx);
                })),
            );
        }
        let unpin_label = self.header_text(cx, keys::sftp::SESSION_UNPIN);
        actions.child(
            self.connection_action(UNPIN_ID, &unpin_label, None, PIN_OFF, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    set_connection_header_pinned(this, tab_id, false);
                    cx.notify();
                })),
        )
    }

    /// One labelled action. The caller attaches the click handler, which must
    /// stop propagation so the strip's background does not hear it too. A
    /// `hint` replaces the label in the tooltip, which is how SFTP shows its
    /// chord.
    fn connection_action(
        &self,
        id: &'static str,
        label: &str,
        hint: Option<String>,
        data: &'static [u8],
        active: bool,
    ) -> Stateful<Div> {
        let colors = self.ui.theme.colors;
        let primary = hsla(colors.primary, 1.0);
        let tooltip = hint.unwrap_or_else(|| label.to_string());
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
            .group(id)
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
            // `TerminalShell.css` lifts the icon, the border and the text to
            // the foreground under the pointer.
            .hover(move |action| {
                action
                    .bg(hsla(colors.muted, 1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .text_color(hsla(colors.foreground, 1.0))
            })
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(
                svg()
                    .data(data)
                    .size(px(ACTION_ICON_SIZE))
                    .text_color(icon_color)
                    .group_hover(id, move |style| {
                        style.text_color(hsla(colors.foreground, 1.0))
                    }),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(text_color)
                    .group_hover(id, move |label| {
                        label.text_color(hsla(colors.foreground, 1.0))
                    })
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

    /// Starts a fresh session generation for an SSH or serial tab and swaps
    /// the pane's view onto it.
    ///
    /// The tab keeps its saved record, its card and its drawer; only the
    /// generation behind the view changes. Opening the new generation closes
    /// the old one, which ends whatever the supervisor was waiting out, so a
    /// Reconnect pressed while the session is backing off starts at once. The
    /// automatic retry policy stays with the core supervisor (P2-21); this is
    /// the explicit attempt the strip's Reconnect button starts.
    pub(super) fn reconnect_tab(&mut self, tab_id: usize, cx: &mut Context<Self>) {
        let Some((connection, kind)) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| reconnect_plan(binding.as_ref()))
        else {
            return;
        };
        let Some(palette) = self
            .tabs
            .get(tab_id)
            .map(|tab| self.tab_palette(&tab.saved, cx))
        else {
            return;
        };
        let binding = self.factory.sessions.open_with_history(
            format!("gpui-{tab_id}"),
            connection,
            INITIAL_GRID,
            INITIAL_CELL,
            palette,
            None,
        );
        // A generation that could not start leaves the pane on the view it
        // had, and the strip's state shows why the attempt failed.
        self.install_generation(tab_id, binding, kind, cx);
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

/// The connection facts one strip draws, taken from the tab's session.
struct ConnectionSummary<'a> {
    /// The window's own key for the pane, which names its test selectors.
    tab_id: usize,
    /// The connection the pane's session was opened with.
    connection: &'a PtyConnectionOptions,
    /// The status the dot and the label show.
    state: ConnectionState,
    /// The latest SSH phase, which the secondary line renders while a
    /// connection opens.
    progress: Option<&'a SshConnectionProgressPayload>,
}

/// Pins or unpins the strip of `tab_id` on its saved record.
pub(super) fn set_connection_header_pinned(prototype: &mut Prototype, tab_id: usize, pinned: bool) {
    if let Some(tab) = prototype.tabs.get_mut(tab_id) {
        tab.saved.set_connection_header_pinned(Some(pinned));
    }
}

/// The catalogue key for one connection state.
pub(super) fn connection_state_key(state: ConnectionState) -> TranslationKey {
    match state {
        ConnectionState::Connected => keys::sftp::SESSION_CONNECTED,
        ConnectionState::Connecting => keys::sftp::SESSION_CONNECTING,
        ConnectionState::Reconnecting => keys::sftp::SESSION_RECONNECTING,
        ConnectionState::Disconnected => keys::sftp::SESSION_DISCONNECTED,
        ConnectionState::Error => keys::sftp::SESSION_ERROR,
    }
}

/// The colour the WebView paints a connection state with.
pub(super) fn connection_state_color(state: ConnectionState, colors: Colors) -> Hsl {
    match state {
        ConnectionState::Connected => colors.success,
        ConnectionState::Connecting | ConnectionState::Reconnecting => colors.warning,
        ConnectionState::Disconnected | ConnectionState::Error => colors.destructive,
    }
}
