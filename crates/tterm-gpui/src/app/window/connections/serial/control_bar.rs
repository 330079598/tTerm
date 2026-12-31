//! The serial tab's control strip: its port and state, then its actions.
//!
//! It mirrors `SerialControlBar.tsx` and the SSH strip's look in
//! `connection_header.rs`: a state dot, the `Serial` badge, the port's path and
//! state on one line, the framing, charset or waiting phase under it, and the
//! nine actions at the right end.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful, TestSupportExt as _, div,
    px, svg,
};
use tterm_core::events::ssh::SshConnectionProgressPayload;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::serial::SerialLine;
use tterm_core::serial::settings::{format_usb_id, serial_summary};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{
    BRACES, CLOCK, MESSAGE_SQUARE_TEXT, PLUG_ZAP, REFRESH_CW, ROTATE_CCW, SEND,
};
use tterm_ui::tokens::gpui::hsla;

use super::actions::SerialRequest;
use super::{
    BAR_DETAIL_ID, BAR_KIND_ID, BAR_PORT_ID, BAR_PROGRESS_ID, BAR_STATE_ID, BAR_STATUS_ID,
    BREAK_ID, DTR_ID, HEX_ID, LOCAL_ECHO_ID, RECONNECT_ID, RESET_ID, RTS_ID, SEND_TOGGLE_ID,
    SerialTabBar, TIMESTAMPS_ID,
};
use crate::app::binding::scoped::ConnectionState;
use crate::app::window::connections::connection_header::{
    connection_state_color, connection_state_key,
};
use crate::app::window::connections::connection_progress::progress_label;

/// The strip's height, which matches the SSH header's minimum.
const CONTROL_HEIGHT: f32 = 30.0;
/// The height of one action's hit area.
const ACTION_HEIGHT: f32 = 22.0;
/// The size an action's icon is drawn at.
const ACTION_ICON_SIZE: f32 = 14.0;

impl SerialTabBar {
    /// The whole strip: the port and its state on the left, the actions on the
    /// right.
    pub(super) fn render_control_bar(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let scoped = self.binding.scoped_state();
        let state = scoped.connection_state();
        let progress = scoped.connection_progress();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .flex_none()
            .min_h(px(CONTROL_HEIGHT))
            .pl(px(12.0))
            .pr(px(8.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.7))
            .bg(hsla(colors.background, 0.7))
            .child(self.render_summary(state, progress, cx))
            .child(self.render_actions(cx))
    }

    /// The state pill and the connection's text: its kind, port and state,
    /// then its details or the phase that keeps it waiting.
    fn render_summary(
        &self,
        state: ConnectionState,
        progress: Option<&SshConnectionProgressPayload>,
        cx: &App,
    ) -> Div {
        let colors = self.theme.colors;
        let muted = hsla(colors.muted_foreground, 1.0);
        let state_color = hsla(connection_state_color(state, colors), 1.0);
        let state_label: SharedString = self.text(cx, connection_state_key(state)).into();
        let kind: SharedString = self.text(cx, keys::serial::CONTROLS_KIND).into();
        let port: SharedString = self.settings.port.clone().into();
        let primary_row = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .id(BAR_KIND_ID)
                    .debug_selector(|| BAR_KIND_ID.to_string())
                    .aria_label(kind.clone())
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(700.0))
                    .text_color(muted)
                    .child(kind)
                    .test_support(),
            )
            .child(
                div()
                    .id(BAR_PORT_ID)
                    .debug_selector(|| BAR_PORT_ID.to_string())
                    .aria_label(port.clone())
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(port)
                    .test_support(),
            )
            .child(
                div()
                    .id(BAR_STATE_ID)
                    .debug_selector(|| BAR_STATE_ID.to_string())
                    .aria_label(state_label.clone())
                    .flex_none()
                    .text_size(px(10.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(state_color)
                    .child(state_label)
                    .test_support(),
            );
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(8.0))
            .child(self.connection_state_mark(state, state_color))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(primary_row)
                    .child(self.render_details(state, progress, cx)),
            )
    }

    /// The 7 px dot of a settled connection, or the hollow one a port shows
    /// while it opens or waits for its device.
    fn connection_state_mark(&self, state: ConnectionState, color: Hsla) -> Stateful<Div> {
        let colors = self.theme.colors;
        let opening = matches!(
            state,
            ConnectionState::Connecting | ConnectionState::Reconnecting
        );
        let dot = if opening {
            div()
                .size(px(7.0))
                .rounded_full()
                .border(px(1.0))
                .border_color(color)
                .bg(hsla(colors.background, 1.0))
        } else {
            div().size(px(7.0)).rounded_full().bg(color)
        };
        div()
            .id(BAR_STATUS_ID)
            .debug_selector(|| BAR_STATUS_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(10.0))
            .child(dot)
    }

    /// The line under the port: the phase the port is waiting through, else
    /// its framing, its charset and its USB device.
    fn render_details(
        &self,
        state: ConnectionState,
        progress: Option<&SshConnectionProgressPayload>,
        cx: &App,
    ) -> Div {
        let colors = self.theme.colors;
        let muted = hsla(colors.muted_foreground, 1.0);
        let separator = hsla(colors.muted_foreground, 0.55);
        // A waiting port has no settings worth showing: the phase is the only
        // news until its device comes back.
        let waiting = (state == ConnectionState::Reconnecting)
            .then_some(progress)
            .flatten();
        let mut row = div().flex().items_center().min_w_0().gap(px(6.0));
        if let Some(progress) = waiting {
            let label: SharedString = progress_label(self.locale.read(cx), progress).into();
            return row.child(
                div()
                    .id(BAR_PROGRESS_ID)
                    .debug_selector(|| BAR_PROGRESS_ID.to_string())
                    .aria_label(label.clone())
                    .flex_none()
                    .max_w(px(460.0))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(muted)
                    .child(label)
                    .test_support(),
            );
        }
        for (index, detail) in self.details(cx).into_iter().enumerate() {
            if index > 0 {
                row = row.child(div().flex_none().size(px(3.0)).rounded_full().bg(separator));
            }
            let selector = format!("{BAR_DETAIL_ID}-{index}");
            let label: SharedString = detail.clone().into();
            row = row.child(
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector.clone())
                    .aria_label(label)
                    .flex_none()
                    .max_w(px(160.0))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(muted)
                    .child(detail)
                    .test_support(),
            );
        }
        row
    }

    /// The facts the secondary line lists, in the WebView's order.
    fn details(&self, cx: &App) -> Vec<String> {
        let mut details = vec![serial_summary(&self.settings)];
        if let Some(encoding) = self.connection.encoding.as_deref() {
            details.push(self.text(cx, encoding_key(encoding)));
        }
        if let Some(usb) = self.settings.usb.as_ref() {
            details.push(format!("USB {}", format_usb_id(usb)));
        }
        details
    }

    /// The nine actions, in the order the WebView draws them.
    fn render_actions(&self, cx: &mut Context<Self>) -> Div {
        let on = self.text(cx, keys::serial::CONTROLS_ON);
        let off = self.text(cx, keys::serial::CONTROLS_OFF);
        let dtr = self.state.dtr;
        let rts = self.state.rts;
        let actions = div().flex_none().flex().items_center().gap(px(2.0));
        actions
            .child(
                self.action_button(
                    DTR_ID,
                    &line_label(&on, &off, "DTR", dtr),
                    self.text(cx, keys::serial::CONTROLS_DTR_HINT),
                    None,
                    dtr == Some(true),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_line(true, cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    RTS_ID,
                    &line_label(&on, &off, "RTS", rts),
                    self.text(cx, keys::serial::CONTROLS_RTS_HINT),
                    None,
                    rts == Some(true),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_line(false, cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    RESET_ID,
                    &self.text(cx, keys::serial::CONTROLS_RESET),
                    self.text(cx, keys::serial::CONTROLS_RESET_HINT),
                    Some(ROTATE_CCW),
                    false,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.reset(cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    BREAK_ID,
                    &self.text(cx, keys::serial::CONTROLS_BREAK),
                    self.text(cx, keys::serial::CONTROLS_BREAK_HINT),
                    Some(PLUG_ZAP),
                    false,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.send_break(cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    HEX_ID,
                    "HEX",
                    self.text(cx, keys::serial::HEX_VIEW_DESC),
                    Some(BRACES),
                    self.binding.serial_hex_view(),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_hex_view(cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    TIMESTAMPS_ID,
                    &self.text(cx, keys::serial::CONTROLS_TIMESTAMPS),
                    self.text(cx, keys::serial::TIMESTAMPS_DESC),
                    Some(CLOCK),
                    self.binding.serial_timestamps(),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_timestamps(cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    LOCAL_ECHO_ID,
                    &self.text(cx, keys::serial::CONTROLS_LOCAL_ECHO),
                    self.text(cx, keys::serial::LOCAL_ECHO_DESC),
                    Some(MESSAGE_SQUARE_TEXT),
                    self.binding.serial_local_echo(),
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_local_echo(cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    SEND_TOGGLE_ID,
                    &self.text(cx, keys::serial::SEND_SEND),
                    self.text(cx, keys::serial::CONTROLS_SEND_HINT),
                    Some(SEND),
                    self.state.show_send_bar,
                )
                .on_click(cx.listener(|bar, _, window, cx| bar.toggle_send_bar(window, cx)))
                .test_support(),
            )
            .child(
                self.action_button(
                    RECONNECT_ID,
                    &self.text(cx, keys::sftp::SESSION_RECONNECT),
                    self.text(cx, keys::serial::CONTROLS_RECONNECT_HINT),
                    Some(REFRESH_CW),
                    false,
                )
                .on_click(cx.listener(|bar, _, window, cx| (bar.hooks.reconnect)(window, cx)))
                .test_support(),
            )
    }

    /// One labelled action. A pressed action takes the accent colour, as the
    /// WebView's `is-active` class does.
    fn action_button(
        &self,
        id: &'static str,
        label: &str,
        hint: String,
        icon: Option<&'static [u8]>,
        active: bool,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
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
        let mut action = div()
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
            .hover(move |action| {
                action
                    .bg(hsla(colors.muted, 1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .text_color(hsla(colors.foreground, 1.0))
            })
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx));
        if let Some(icon) = icon {
            action = action.action_glyph(
                svg()
                    .data(icon)
                    .size(px(ACTION_ICON_SIZE))
                    .text_color(icon_color)
                    .group_hover(id, move |style| {
                        style.text_color(hsla(colors.foreground, 1.0))
                    }),
                icon,
            );
        }
        action = action.child(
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
}

/// The label of a line whose level is known, or just its name until it is.
fn line_label(on: &str, off: &str, name: &str, level: Option<bool>) -> String {
    match level {
        Some(level) => format!("{name} {}", if level { on } else { off }),
        None => name.to_string(),
    }
}

/// The catalogue key of one charset's label.
fn encoding_key(encoding: &str) -> TranslationKey {
    match encoding {
        "gbk" => keys::CONNECTION_ENCODING_GBK,
        "gb18030" => keys::CONNECTION_ENCODING_GB18030,
        "big5" => keys::CONNECTION_ENCODING_BIG5,
        "shift_jis" => keys::CONNECTION_ENCODING_SHIFT_JIS,
        "euc-jp" => keys::CONNECTION_ENCODING_EUC_JP,
        "euc-kr" => keys::CONNECTION_ENCODING_EUC_KR,
        "windows-1252" => keys::CONNECTION_ENCODING_WINDOWS_1252,
        "windows-1251" => keys::CONNECTION_ENCODING_WINDOWS_1251,
        "koi8-r" => keys::CONNECTION_ENCODING_KOI8_R,
        _ => keys::CONNECTION_ENCODING_UTF_8,
    }
}

impl SerialTabBar {
    /// Sets or clears one modem line.
    fn toggle_line(&mut self, dtr: bool, cx: &mut Context<Self>) {
        let next = if dtr {
            self.state.dtr != Some(true)
        } else {
            self.state.rts != Some(true)
        };
        let request = if dtr {
            SerialRequest::SetSignals {
                dtr: Some(next),
                rts: None,
            }
        } else {
            SerialRequest::SetSignals {
                dtr: None,
                rts: Some(next),
            }
        };
        self.run_action(
            request,
            keys::serial::CONTROLS_FAILED,
            cx,
            move |bar, cx| {
                bar.state
                    .set_level(dtr.then_some(next), (!dtr).then_some(next));
                cx.notify();
            },
        );
    }

    /// Pulses RTS, which resets the ESP32 and most USB serial boards.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.run_action(
            SerialRequest::PulseLine {
                line: SerialLine::Rts,
            },
            keys::serial::CONTROLS_FAILED,
            cx,
            |bar, cx| {
                // The pulse leaves RTS released.
                bar.state.set_level(None, Some(false));
                cx.notify();
            },
        );
    }

    /// Holds the line in a break for a moment.
    fn send_break(&mut self, cx: &mut Context<Self>) {
        self.run_action(
            SerialRequest::Break,
            keys::serial::CONTROLS_FAILED,
            cx,
            |_, cx| cx.notify(),
        );
    }

    /// Shows the port's output as hex, or as text again.
    fn toggle_hex_view(&mut self, cx: &mut Context<Self>) {
        let hex = !self.binding.serial_hex_view();
        self.run_action(
            SerialRequest::SetView { hex },
            keys::serial::CONTROLS_FAILED,
            cx,
            move |bar, cx| {
                // The display the next reconnect opens with follows the port,
                // so a reopened device keeps showing hex.
                bar.binding.set_serial_hex_view(hex);
                cx.notify();
            },
        );
    }

    /// Stamps each output line with its arrival time, or stops doing so.
    fn toggle_timestamps(&mut self, cx: &mut Context<Self>) {
        self.binding
            .set_serial_timestamps(!self.binding.serial_timestamps());
        cx.notify();
    }

    /// Echoes typed text into the display, or stops doing so.
    fn toggle_local_echo(&mut self, cx: &mut Context<Self>) {
        self.binding
            .set_serial_local_echo(!self.binding.serial_local_echo());
        cx.notify();
    }
}
