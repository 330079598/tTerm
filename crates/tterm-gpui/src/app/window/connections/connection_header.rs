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
use gpui_kit::{
    App, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful, TestSupportExt as _, div,
    px, svg,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal_view::view::scrollbar::SCROLLBAR_WIDTH;
use tterm_ui::components::icons::{ACTIVITY, GLOBE, PIN, PIN_OFF, ROTATE_CCW, ROUTE, icon};
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::window::connections::connection_progress::{connection_display, progress_label};
use crate::app::window::{Prototype, WindowTab};
use crate::app_window::theme;

/// The pinned strip's root, whose background closes an open drawer.
pub(in crate::app::window) const HEADER_ID: &str = "connection-header";
/// The action that toggles the pane's SFTP drawer.
pub(in crate::app::window) const SFTP_BUTTON_ID: &str = "connection-header-sftp-button";
/// The action that shows or hides the pane's server monitor.
pub(in crate::app::window) const MONITOR_BUTTON_ID: &str = "connection-header-monitor-button";
/// The action that starts a fresh session generation.
pub(in crate::app::window) const RECONNECT_ID: &str = "connection-header-reconnect";
/// The action that unpins the strip.
pub(in crate::app::window) const UNPIN_ID: &str = "connection-header-unpin";
/// The badge that counts the jump hosts of the route.
pub(in crate::app::window) const ROUTE_ID: &str = "connection-header-route";
/// The chip an unpinned strip leaves at the pane's top right.
pub(in crate::app::window) const RESTORE_ID: &str = "connection-header-restore";
/// The progress label the strip shows while a connection opens.
pub(in crate::app::window) const PROGRESS_ID: &str = "connection-header-progress";
/// The spinner that stands in for the state dot while a connection opens.
pub(in crate::app::window) const SPINNER_ID: &str = "connection-header-spinner";
/// One static detail of a settled connection.
pub(in crate::app::window) const DETAIL_ID: &str = "connection-header-detail";

/// The strip's height, which is also the band the Terminal reserves for it.
///
/// React sets the strip's `min-height: 28px`; the native strip uses the exact
/// height so the band it paints in and the band the Terminal keeps clear can
/// never disagree.
pub(in crate::app::window) const HEADER_HEIGHT: f32 = 28.0;
/// The height of one action's hit area.
const ACTION_HEIGHT: f32 = 22.0;
/// The size Lucide draws an action's icon at.
const ACTION_ICON_SIZE: f32 = 14.0;

/// The colors an SSH strip paints its text and actions with, derived from the
/// tab's terminal palette so the text stays legible over the terminal's own
/// background. The pinned strip has no background of its own: the terminal
/// behind it paints one continuous color from the pane's top edge down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::window) struct HeaderPalette {
    /// The connection's primary text.
    pub(in crate::app::window) foreground: Hsla,
    /// Labels and icons that should recede behind the connection name.
    pub(in crate::app::window) muted: Hsla,
    /// The dot that separates two details.
    pub(in crate::app::window) separator: Hsla,
    /// The background an action takes under the pointer.
    pub(in crate::app::window) action_hover: Hsla,
    /// The border an action takes under the pointer.
    pub(in crate::app::window) action_hover_border: Hsla,
    /// The accent of an active action.
    pub(in crate::app::window) primary: Hsla,
    /// The status color of a connected session.
    pub(in crate::app::window) success: Hsla,
    /// The status color of a connecting session.
    pub(in crate::app::window) warning: Hsla,
    /// The status color of a disconnected or failed session.
    pub(in crate::app::window) destructive: Hsla,
}

impl HeaderPalette {
    /// Derives the strip's colors from a palette and the theme that supplies
    /// its semantic status colors.
    fn from_palette(palette: &TerminalPalette, colors: Colors) -> Self {
        let foreground = terminal_hsla(palette.foreground);
        Self {
            foreground,
            muted: foreground.alpha(0.68),
            separator: foreground.alpha(0.42),
            action_hover: foreground.alpha(0.10),
            action_hover_border: foreground.alpha(0.18),
            primary: hsla(colors.primary, 1.0),
            success: hsla(colors.success, 1.0),
            warning: hsla(colors.warning, 1.0),
            destructive: hsla(colors.destructive, 1.0),
        }
    }

    /// The color the strip paints one connection state with.
    fn state_color(&self, state: ConnectionState) -> Hsla {
        match state {
            ConnectionState::Connected => self.success,
            ConnectionState::Connecting | ConnectionState::Reconnecting => self.warning,
            ConnectionState::Disconnected | ConnectionState::Error => self.destructive,
        }
    }
}

impl Prototype {
    /// Whether `tab` shows its SSH header. A tab that never chose stays
    /// pinned, as `connectionHeaderPinned ?? true` does in the WebView.
    pub(in crate::app::window) fn connection_header_pinned(&self, tab: &WindowTab) -> bool {
        tab.saved.connection_header_pinned.unwrap_or(true)
    }

    /// The pinned SSH strip above a pane, or `None` on a local tab, an
    /// unpinned SSH tab and a split pane without an SSH session.
    pub(in crate::app::window) fn connection_header(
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
        // The Terminal's track plus its right padding is the width the strip
        // has to leave uncovered, so a click there reaches the scrollbar.
        let scrollbar_gutter = f32::from(tab.view.read(cx).padding().right) + SCROLLBAR_WIDTH;
        let palette = self.connection_header_palette(tab, cx);
        Some(self.render_connection_header(
            tab_id,
            binding,
            &connection,
            palette,
            scrollbar_gutter,
            cx,
        ))
    }

    /// The band a pinned strip covers at the top of `tab_id`'s terminal.
    ///
    /// It is zero unless the tab has a pinned SSH strip to draw: the Terminal
    /// only reserves space that something is actually painted in.
    pub(in crate::app::window) fn connection_header_inset(&self, tab_id: usize) -> f32 {
        let Some(tab) = self.tabs.get(tab_id) else {
            return 0.0;
        };
        let Some(binding) = tab.binding.as_ref().filter(|binding| binding.is_ssh()) else {
            return 0.0;
        };
        if !self.connection_header_pinned(tab) || binding.sftp_connection().is_none() {
            return 0.0;
        }
        HEADER_HEIGHT
    }

    /// Tells every terminal view how much of its top the pinned strip covers.
    ///
    /// The render pass owns this band rather than the tab's own creation, so a
    /// pin, an unpin or a change of binding takes effect on the next frame.
    pub(in crate::app::window) fn sync_connection_header_insets(&self, cx: &mut Context<Self>) {
        let insets = self
            .tabs
            .ordered()
            .map(|(tab_id, tab)| (tab.view.clone(), self.pane_top_inset(tab_id, cx)))
            .collect::<Vec<_>>();
        for (view, inset) in insets {
            view.update(cx, |view, cx| view.set_top_inset(inset, cx));
        }
    }

    /// The strip's colors, taken from the tab's terminal palette. A
    /// connection theme that resolves also supplies the semantic status
    /// colors, so an active action and the state dot belong to the same theme
    /// as the pane; without one they stay on the window theme.
    pub(in crate::app::window) fn connection_header_palette(
        &self,
        tab: &WindowTab,
        cx: &App,
    ) -> HeaderPalette {
        let palette = self.tab_palette(&tab.saved, cx);
        let config = self.factory.config.read(cx);
        let resolved = tab
            .saved
            .connection
            .as_ref()
            .and_then(|connection| connection.terminal_theme.as_deref())
            .and_then(|theme_id| theme::resolve_theme_id(theme_id, config.custom_themes()));
        let colors = resolved.map_or(self.ui.theme.colors, |resolved| resolved.ui.colors);
        HeaderPalette::from_palette(&palette, colors)
    }

    /// The floating chip an unpinned SSH header leaves behind, which pins the
    /// strip again when it is clicked.
    pub(in crate::app::window) fn connection_header_restore(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        tab.binding.as_ref().filter(|binding| binding.is_ssh())?;
        if self.connection_header_pinned(tab) {
            return None;
        }
        let palette = self.connection_header_palette(tab, cx);
        // The chip floats over terminal text, so unlike the pinned strip it
        // paints its own translucent pill to keep the label readable.
        let chip_bg = terminal_hsla(self.tab_palette(&tab.saved, cx).background);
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
                .border_color(palette.foreground.alpha(0.18))
                .bg(chip_bg.alpha(0.88))
                .text_size(px(12.0))
                .font_weight(FontWeight(500.0))
                .text_color(palette.foreground.alpha(0.72))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .hover(move |chip| {
                    chip.bg(chip_bg)
                        .text_color(palette.foreground)
                        .border_color(palette.foreground.alpha(0.38))
                })
                .child(icon(PIN, palette.foreground.alpha(0.72), 14.0))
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
    ///
    /// The strip is transparent: the terminal underneath paints the background,
    /// and `scrollbar_gutter` keeps its right end clear of the scrollbar track
    /// so the pointer reaches the track at the very top of the pane.
    fn render_connection_header(
        &self,
        tab_id: usize,
        binding: &Rc<TabBinding>,
        connection: &PtyConnectionOptions,
        palette: HeaderPalette,
        scrollbar_gutter: f32,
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
            .occlude()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            // `TerminalShell.css` gives the strip a 28 px minimum height and
            // 12 px left and 10 px right insets. Without a background it has to
            // be exactly as tall as the inset the terminal reserves, or it
            // would cover the first row.
            .h(px(HEADER_HEIGHT))
            .pl(px(12.0))
            .pr(px(6.0))
            // The margin, not padding, is what takes the strip out of the
            // scrollbar's way: the right edge has to stop before the track.
            .mr(px(scrollbar_gutter))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The actions stop their own clicks, so this is the strip
                // itself, which occludes the terminal below it: it closes an
                // open drawer and gives the keyboard back to the terminal,
                // as `useSftpDrawerToggle` does.
                this.focus_pane(tab_id, window, cx);
                this.close_active_sftp(window, cx);
            }))
            .child(self.connection_summary(summary, palette, cx))
            .child(self.connection_actions(tab_id, connection, palette, cx))
    }

    /// The state mark and the connection's text: its protocol, address and
    /// state, then its details or the progress label while the connection
    /// opens.
    fn connection_summary(
        &self,
        summary: ConnectionSummary<'_>,
        palette: HeaderPalette,
        cx: &App,
    ) -> Div {
        let ConnectionSummary {
            tab_id,
            connection,
            state,
            progress,
        } = summary;
        let state_color = palette.state_color(state);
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
                    .text_color(palette.muted)
                    .child("SSH"),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(palette.foreground)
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
                secondary_row = secondary_row.child(
                    div()
                        .flex_none()
                        .size(px(3.0))
                        .rounded_full()
                        .bg(palette.separator),
                );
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
                    .text_color(palette.muted)
                    .child(detail)
                    .test_support(),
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
                &[],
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
        palette: HeaderPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let jumps = connection.jump_hosts.len();
        let mut actions = div().flex_none().flex().items_center().gap(px(2.0));
        if jumps > 0 {
            let route_label: SharedString = self
                .header_text_with(cx, keys::sftp::SESSION_JUMP_ROUTE, Some(jumps), &[])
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
                    .text_color(palette.muted)
                    .aria_label(route_label)
                    .tooltip(move |window, cx| {
                        Tooltip::new(route_tooltip.clone()).build(window, cx)
                    })
                    .child(icon(ROUTE, palette.muted, 13.0))
                    .child(format!("{jumps}"))
                    .test_support(),
            );
        }
        let reconnect_label = self.header_text(cx, keys::sftp::SESSION_RECONNECT);
        actions = actions.child(
            self.connection_action(
                RECONNECT_ID,
                &reconnect_label,
                None,
                ROTATE_CCW,
                false,
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.reconnect_tab(tab_id, Some(window), cx);
            })),
        );
        let sftp_label = self.header_text(cx, keys::sftp::TITLE);
        let sftp_hint = self.shortcut_hint(&sftp_label, KeymapActionId::SftpToggle);
        actions = actions.child(
            // React never marks SFTP as active: the drawer covers the pane,
            // and Monitor is the only action that keeps a pressed look.
            self.connection_action(
                SFTP_BUTTON_ID,
                &sftp_label,
                Some(sftp_hint),
                GLOBE,
                false,
                palette,
            )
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
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_server_monitor(tab_id, cx);
                })),
            );
        }
        let unpin_label = self.header_text(cx, keys::sftp::SESSION_UNPIN);
        actions.child(
            self.connection_action(UNPIN_ID, &unpin_label, None, PIN_OFF, false, palette)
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
        palette: HeaderPalette,
    ) -> Stateful<Div> {
        let primary = palette.primary;
        let tooltip = hint.unwrap_or_else(|| label.to_string());
        let label: SharedString = label.to_string().into();
        let (icon_color, text_color): (Hsla, Hsla) = if active {
            (primary, primary)
        } else {
            (palette.muted, palette.muted)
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
                    .bg(palette.action_hover)
                    .border_color(palette.action_hover_border)
                    .text_color(palette.foreground)
            })
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(
                svg()
                    .data(data)
                    .size(px(ACTION_ICON_SIZE))
                    .text_color(icon_color)
                    .group_hover(id, move |style| style.text_color(palette.foreground)),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(text_color)
                    .group_hover(id, move |label| label.text_color(palette.foreground))
                    .child(label),
            );
        if active {
            action
                .bg(primary.alpha(0.12))
                .border_color(primary.alpha(0.32))
        } else {
            action.border_color(primary.alpha(0.0))
        }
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

/// Converts a shared terminal palette color to GPUI's normalized color type.
fn terminal_hsla(color: Rgba) -> Hsla {
    Hsla::from(gpui_kit::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    })
}

/// Pins or unpins the strip of `tab_id` on its saved record.
pub(in crate::app::window) fn set_connection_header_pinned(
    prototype: &mut Prototype,
    tab_id: usize,
    pinned: bool,
) {
    if let Some(tab) = prototype.tabs.get_mut(tab_id) {
        tab.saved.set_connection_header_pinned(Some(pinned));
    }
}

/// The catalogue key for one connection state.
pub(in crate::app::window) fn connection_state_key(state: ConnectionState) -> TranslationKey {
    match state {
        ConnectionState::Connected => keys::sftp::SESSION_CONNECTED,
        ConnectionState::Connecting => keys::sftp::SESSION_CONNECTING,
        ConnectionState::Reconnecting => keys::sftp::SESSION_RECONNECTING,
        ConnectionState::Disconnected => keys::sftp::SESSION_DISCONNECTED,
        ConnectionState::Error => keys::sftp::SESSION_ERROR,
    }
}

/// The colour the WebView paints a connection state with.
pub(in crate::app::window) fn connection_state_color(
    state: ConnectionState,
    colors: Colors,
) -> Hsl {
    match state {
        ConnectionState::Connected => colors.success,
        ConnectionState::Connecting | ConnectionState::Reconnecting => colors.warning,
        ConnectionState::Disconnected | ConnectionState::Error => colors.destructive,
    }
}
