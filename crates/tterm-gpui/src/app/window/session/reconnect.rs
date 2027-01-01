//! Reopening a closed SSH or serial generation, and the hint that offers it.
//!
//! A reconnect replaces the session behind a tab while keeping the tab, its
//! card and its split slot. The strip, the serial bar, the keyboard and the
//! floating hint all start the same attempt here. When the new generation
//! cannot start, the pane says why and keeps waiting for the next press.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, SharedString, Stateful, Window, div, px};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;

use super::super::lifecycle::generation::GenerationKind;
use super::super::{INITIAL_CELL, INITIAL_GRID, Prototype};
use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::session::SessionReplay;
use crate::locale::Locale;

/// The floating hint that offers a reconnect while a pane waits.
pub(in crate::app::window) const RECONNECT_HINT_ID: &str = "reconnect-hint-bar";
/// The hint's action, which starts the reconnect.
pub(in crate::app::window) const RECONNECT_HINT_ACTION_ID: &str = "reconnect-hint-action";
/// The widest the hint's text grows before its two lines truncate.
const HINT_TEXT_MAX_WIDTH: f32 = 360.0;

/// The connection and generation kind a Reconnect press opens for a tab.
///
/// A serial tab reopens its port with the HEX, timestamp and echo choices the
/// control bar last set; an SSH tab reopens the connection its drawer reused.
/// A local tab has nothing to reconnect, so it returns none.
pub(in crate::app::window) fn reconnect_plan(
    binding: &TabBinding,
) -> Option<(PtyConnectionOptions, GenerationKind)> {
    if let Some(connection) = binding.network_connection() {
        return Some((connection, GenerationKind::Network));
    }
    if binding.is_serial() {
        return binding
            .serial_connection()
            .map(|connection| (connection, GenerationKind::Serial));
    }
    binding
        .sftp_connection()
        .map(|connection| (connection, GenerationKind::Ssh))
}

/// Translates the press-any-key hint, falling back to its catalogue key.
pub(in crate::app::window) fn press_any_key_hint_for_locale(locale: &Locale) -> String {
    locale
        .text(keys::connection::SESSION_PRESS_ANY_KEY_TO_RETRY)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the reconnect hint: {error}");
            keys::connection::SESSION_PRESS_ANY_KEY_TO_RETRY
                .as_str()
                .to_string()
        })
}

/// The status and supporting line a waiting pane's floating hint shows.
pub(in crate::app::window) struct ReconnectHintContent {
    /// The line naming what happened to the connection.
    pub(in crate::app::window) title: String,
    /// The line that says what to do next, or why the last attempt failed.
    pub(in crate::app::window) detail: String,
}

/// Builds the two lines the floating hint shows for a waiting pane.
///
/// A plain disconnect names the connection that closed and how to bring it
/// back. An error names the failed reconnect and, when the session saved one,
/// shows the start error as its supporting line so the reason stays readable
/// beside the retry action; without one it still says how to retry.
pub(in crate::app::window) fn reconnect_hint_content(
    locale: &Locale,
    connection: Option<&PtyConnectionOptions>,
    state: ConnectionState,
    start_error: Option<&str>,
    retry_hint: &str,
) -> ReconnectHintContent {
    let title = match state {
        ConnectionState::Error => reconnect_failed_title(locale),
        _ => disconnected_title(locale, connection),
    };
    let detail = match (state, start_error) {
        (ConnectionState::Error, Some(error)) => error.to_string(),
        _ => retry_hint.to_string(),
    };
    ReconnectHintContent { title, detail }
}

/// The localized line naming a connection that closed without a failure.
fn disconnected_title(locale: &Locale, connection: Option<&PtyConnectionOptions>) -> String {
    let address = match connection {
        Some(connection) => {
            crate::app::window::connections::connection_progress::connection_display(
                locale, connection,
            )
        }
        None => locale
            .text(keys::connection::SESSION_UNKNOWN_HOST)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the disconnected address: {error}");
                keys::connection::SESSION_UNKNOWN_HOST.as_str().to_string()
            }),
    };
    let arguments = [("address", ArgumentValue::Text(address.as_str()))];
    locale
        .translate(
            TranslationRequest::new(keys::connection::SESSION_CONNECTION_DISCONNECTED)
                .arguments(&arguments),
        )
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the disconnected hint: {error}");
            format!("{address}: connection disconnected")
        })
}

/// The localized line naming a reconnect that failed.
fn reconnect_failed_title(locale: &Locale) -> String {
    locale
        .text(keys::connection::SESSION_RECONNECT_FAILED_WITHOUT_REASON)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the reconnect failure: {error}");
            keys::connection::SESSION_RECONNECT_FAILED_WITHOUT_REASON
                .as_str()
                .to_string()
        })
}

impl Prototype {
    /// Starts a fresh session generation for an SSH or serial tab and swaps
    /// the pane's view onto it.
    ///
    /// The tab keeps its saved record, its card and its drawer; only the
    /// generation behind the view changes. Opening the new generation closes
    /// the old one, which ends whatever the supervisor was waiting out, so a
    /// Reconnect pressed while the session is backing off starts at once. The
    /// automatic retry policy stays with the core supervisor; this is
    /// the explicit attempt the strip's Reconnect button starts.
    pub(in crate::app::window) fn reconnect_tab(
        &mut self,
        tab_id: usize,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_id) else {
            return;
        };
        let (connection, kind) = if let Some(pending) = tab.pending_connection.as_deref() {
            use tterm_core::workspace::tab::TabType;
            let kind = match tab.saved.tab_type {
                TabType::Ssh => GenerationKind::Ssh,
                TabType::Telnet | TabType::RawTcp => GenerationKind::Network,
                TabType::Serial => GenerationKind::Serial,
                TabType::Terminal => GenerationKind::Local {
                    shell: pending.terminal_shell.clone(),
                    custom_path: pending.terminal_shell_custom_path.clone(),
                },
                _ => return,
            };
            (pending.clone(), kind)
        } else if let Some(plan) = tab.binding.as_deref().and_then(reconnect_plan) {
            plan
        } else {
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
            SessionReplay::default(),
        );
        // A generation that could not start leaves the pane on the view it
        // had, so the failure and the next press go into that view.
        if !self.install_generation(tab_id, Rc::clone(&binding), kind, window.as_deref_mut(), cx) {
            self.fail_reconnect(tab_id, &binding, cx);
        } else if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.pending_connection = None;
            if let Some(window) = window {
                self.review_startup_commands(tab_id, window, cx);
            }
        }
    }

    /// The press-any-key hint in the window's current language.
    pub(in crate::app::window) fn press_any_key_hint(&self, cx: &App) -> String {
        press_any_key_hint_for_locale(self.ui.locale.read(cx))
    }

    /// The floating hint a disconnected SSH or serial pane shows.
    ///
    /// Returns `None` while the pane is connected, for a local pane and for a
    /// tab whose session never waited for a reconnect.
    pub(in crate::app::window) fn reconnect_hint_bar(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        let binding = tab.binding.as_ref()?;
        if !binding.capabilities().reconnect {
            return None;
        }
        let scoped = binding.scoped_state();
        if !scoped.waiting_for_reconnect() {
            return None;
        }
        let theme = self.ui.theme;
        let colors = theme.colors;
        let state = scoped.connection_state();
        let failed = state == ConnectionState::Error;
        let (dot, border) = if failed {
            (hsla(colors.destructive, 1.0), hsla(colors.destructive, 0.4))
        } else {
            (hsla(colors.warning, 1.0), hsla(colors.warning, 0.4))
        };
        let retry_hint = self.press_any_key_hint(cx);
        let connection = binding
            .sftp_connection()
            .or_else(|| binding.network_connection())
            .or_else(|| binding.serial_connection());
        let content = reconnect_hint_content(
            self.ui.locale.read(cx),
            connection.as_ref(),
            state,
            scoped.start_error(),
            &retry_hint,
        );
        let title: SharedString = content.title.into();
        let detail: SharedString = content.detail.into();
        let action: SharedString = reconnect_label(self.ui.locale.read(cx)).into();
        Some(
            div()
                .id(RECONNECT_HINT_ID)
                .debug_selector(|| RECONNECT_HINT_ID.to_string())
                .absolute()
                .bottom(px(16.0))
                .left(px(0.0))
                .right(px(0.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id(("reconnect-hint-card", tab_id))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .min_h(px(32.0))
                        .py(px(4.0))
                        .pl(px(12.0))
                        .pr(px(6.0))
                        .rounded_full()
                        .border(px(1.0))
                        .border_color(border)
                        .bg(hsla(colors.background, 0.95))
                        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                        .child(div().flex_none().size(px(7.0)).rounded_full().bg(dot))
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(HINT_TEXT_MAX_WIDTH))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .id(("reconnect-hint-text", tab_id))
                                        .min_w_0()
                                        .truncate()
                                        .line_height(px(14.0))
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight(600.0))
                                        .text_color(hsla(colors.foreground, 1.0))
                                        .aria_label(title.clone())
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .id(("reconnect-hint-detail", tab_id))
                                        .min_w_0()
                                        .truncate()
                                        .line_height(px(13.0))
                                        .text_size(px(10.0))
                                        .text_color(hsla(colors.muted_foreground, 1.0))
                                        .aria_label(detail.clone())
                                        .child(detail),
                                ),
                        )
                        .child(
                            button(
                                RECONNECT_HINT_ACTION_ID,
                                action.clone(),
                                Variant::Default,
                                ButtonSize::Xs,
                                ButtonState::default(),
                                theme,
                            )
                            .debug_selector(|| RECONNECT_HINT_ACTION_ID.to_string())
                            .role(Role::Button)
                            .aria_label(action)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.reconnect_tab(tab_id, Some(window), cx);
                                },
                            )),
                        ),
                ),
        )
    }

    /// Leaves the reason a reconnect failed in the pane and waits for a key.
    fn fail_reconnect(&mut self, tab_id: usize, binding: &Rc<TabBinding>, cx: &mut Context<Self>) {
        let scoped = binding.scoped_state();
        let session_nonce = scoped.session_nonce();
        let error = scoped.start_error().map(str::to_string);
        binding.set_connection_state(session_nonce, ConnectionState::Error);
        binding.set_waiting_for_reconnect(session_nonce, true);
        let Some(view) = self.tabs.get(tab_id).map(|tab| tab.view.clone()) else {
            return;
        };
        let locale = self.ui.locale.read(cx);
        let hint = press_any_key_hint_for_locale(locale);
        let leading_newline = view.read(cx).model().snapshot().cursor().point.column != 0;
        let text = reconnect_failure_banner(locale, error.as_deref(), &hint, leading_newline);
        view.read(cx).model().write(text.as_bytes());
        view.update(cx, |view, cx| {
            view.set_text_input_enabled(false, cx);
            view.notify_output(cx);
        });
        if binding.is_serial() {
            self.notify_serial_bar(binding, cx);
        }
        cx.notify();
    }
}

/// Translates the hint's reconnect action, falling back to its catalogue key.
fn reconnect_label(locale: &Locale) -> String {
    locale
        .text(keys::sftp::SESSION_RECONNECT)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the reconnect action: {error}");
            keys::sftp::SESSION_RECONNECT.as_str().to_string()
        })
}

/// The banner a failed manual reconnect writes into the terminal.
fn reconnect_failure_banner(
    locale: &Locale,
    error: Option<&str>,
    hint: &str,
    leading_newline: bool,
) -> String {
    let leading = if leading_newline { "\r\n" } else { "" };
    // The hint ends without a newline, so the cursor stays on its row and the
    // next failure or reconnect starts from a column above zero.
    let failure = reconnect_failed_text(locale, error);
    format!("{leading}\x1b[31m[{failure}]\x1b[0m\r\n\x1b[36m{hint}\x1b[0m")
}

/// The localized line that names a failed reconnect before its reason.
fn reconnect_failed_text(locale: &Locale, error: Option<&str>) -> String {
    match error {
        Some(error) => {
            let arguments = [("reason", ArgumentValue::Text(error))];
            locale
                .translate(
                    TranslationRequest::new(keys::connection::SESSION_RECONNECT_FAILED)
                        .arguments(&arguments),
                )
                .unwrap_or_else(|translation_error| {
                    eprintln!(
                        "tterm-gpui: failed to translate the reconnect failure: \
                         {translation_error}"
                    );
                    format!("Reconnect failed: {error}")
                })
        }
        None => locale
            .text(keys::connection::SESSION_RECONNECT_FAILED_WITHOUT_REASON)
            .unwrap_or_else(|translation_error| {
                eprintln!(
                    "tterm-gpui: failed to translate the reconnect failure: \
                     {translation_error}"
                );
                "Reconnect failed".to_string()
            }),
    }
}
