//! The alert a local pane shows when its shell could not start, ported from
//! `LocalShellFailedBar.tsx`.
//!
//! A shell whose path or arguments are wrong leaves a dead pane. Instead of
//! making the user find the tab again, the pane floats a bar over the terminal
//! that says why it failed and offers the three ways out the WebView offers:
//! fix the shell in Settings, try it again, or open another shell in the same
//! tab. The tab keeps its card and its split slot throughout, because every
//! action replaces the session generation rather than the tab.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::config::AppConfig;
use tterm_core::config::local_shells::LocalShell;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::local_shells::connections::starts_as_saved;
use tterm_core::workspace::local_shells::saved::{failed_shell_fallback, own_shell_choice};
use tterm_core::workspace::local_shells::types::{LocalShellChoice, ShellConfig};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::tokens::gpui::hsla;

use super::super::lifecycle::generation::GenerationKind;
use super::super::{INITIAL_CELL, INITIAL_GRID, Prototype, WindowTab};
use super::session_workspace;
use crate::app::session::SessionReplay;

#[path = "local_shell_exited_bar.rs"]
pub(in crate::app::window) mod local_shell_exited_bar;

/// The alert's root, which the tests read back.
pub(in crate::app::window) const FAILED_BAR_ID: &str = "local-shell-failed-bar";
/// The action that starts the same shell again.
pub(in crate::app::window) const FAILED_RETRY_ID: &str = "local-shell-failed-retry";
/// The action that opens the shell's settings.
pub(in crate::app::window) const FAILED_EDIT_ID: &str = "local-shell-failed-edit";
/// The action that opens the fallback shell in this tab.
pub(in crate::app::window) const FAILED_FALLBACK_ID: &str = "local-shell-failed-fallback";

/// The widest the bar grows before the error text truncates.
const BAR_MAX_WIDTH: f32 = 560.0;
/// The widest the truncated error text grows.
const ERROR_MAX_WIDTH: f32 = 360.0;

impl Prototype {
    /// The alert a local pane shows while its shell failed to start.
    ///
    /// Returns `None` for a pane whose shell started, for an SSH or serial
    /// pane and for a tab that never had a session to fail.
    pub(in crate::app::window) fn local_shell_failed_bar(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(tab_id)?;
        // A tab whose local shell already ran and ended is handled by the
        // ended bar, so the failed alert never offers its fallback shell there.
        let binding = tab
            .binding
            .as_ref()
            .filter(|binding| !binding.capabilities().reconnect && !binding.local_has_exited())?;
        let error = binding.scoped_state().start_error()?.to_string();
        let (own, fallback) = {
            let config = self.factory.config.read(cx).config();
            let shells = ShellConfig::from(config);
            let own = failed_own_shell(tab, config);
            (
                own,
                failed_shell_fallback(tab.saved.connection.as_ref(), &shells),
            )
        };
        let colors = self.ui.theme.colors;
        let theme = self.ui.theme;
        let title = self.failed_bar_text(cx, keys::connection::LOCAL_SHELL_START_FAILED);
        let retry_label = self.failed_bar_text(cx, keys::connection::LOCAL_SHELL_RETRY);
        let mut actions = div().flex_none().flex().items_center().gap(px(8.0));
        if own.is_some() {
            let label = self.failed_bar_text(cx, keys::connection::LOCAL_SHELL_EDIT_THIS);
            actions = actions.child(
                button(
                    FAILED_EDIT_ID,
                    label.clone(),
                    Variant::Outline,
                    ButtonSize::Xs,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| FAILED_EDIT_ID.to_string())
                .role(Role::Button)
                .aria_label(label)
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.edit_failed_local_shell(window, cx);
                })),
            );
        }
        actions = actions.child(
            button(
                FAILED_RETRY_ID,
                retry_label.clone(),
                Variant::Outline,
                ButtonSize::Xs,
                ButtonState::default(),
                theme,
            )
            .debug_selector(|| FAILED_RETRY_ID.to_string())
            .role(Role::Button)
            .aria_label(retry_label)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.retry_local_tab(tab_id, window, cx);
            })),
        );
        if let Some(fallback) = fallback {
            let key = if fallback.replaces_default {
                keys::connection::LOCAL_SHELL_OPEN_AUTO
            } else {
                keys::connection::LOCAL_SHELL_OPEN_DEFAULT
            };
            let label = self.failed_bar_text(cx, key);
            let choice = fallback.choice;
            actions = actions.child(
                button(
                    FAILED_FALLBACK_ID,
                    label.clone(),
                    Variant::Default,
                    ButtonSize::Xs,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| FAILED_FALLBACK_ID.to_string())
                .role(Role::Button)
                .aria_label(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.restart_local_tab_with(tab_id, choice.clone(), window, cx);
                })),
            );
        }
        Some(
            div()
                .id(FAILED_BAR_ID)
                .debug_selector(|| FAILED_BAR_ID.to_string())
                .absolute()
                .top(px(12.0))
                .left(px(0.0))
                .right(px(0.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w(px(BAR_MAX_WIDTH))
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(12.0))
                        .gap_y(px(8.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(hsla(colors.destructive, 0.4))
                        .bg(hsla(colors.background, 0.97))
                        .p(px(8.0))
                        .pl(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 16.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight(600.0))
                                                .text_color(hsla(colors.foreground, 1.0))
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .id("local-shell-failed-error")
                                                .aria_label(error.clone())
                                                .max_w(px(ERROR_MAX_WIDTH))
                                                .truncate()
                                                .text_size(px(10.0))
                                                .text_color(hsla(colors.muted_foreground, 1.0))
                                                .child(error),
                                        ),
                                ),
                        )
                        .child(actions),
                ),
        )
    }

    /// Restarts the failed tab with the shell it was opened with.
    ///
    /// A shell the user fixed in Settings since the tab opened is tried as it
    /// is now, which is what the WebView's `edited ? ownShellChoice : retry`
    /// does.
    pub(in crate::app::window) fn retry_local_tab(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_id) else {
            return;
        };
        let config = self.factory.config.read(cx).config().clone();
        let connection = tab.saved.connection.as_ref();
        let edited = failed_own_shell(tab, &config)
            .filter(|shell| !starts_as_saved(connection, shell))
            .map(|shell| own_shell_choice(&shell));
        let options = match edited {
            Some(choice) => session_workspace::launch::local_options_for_choice(&choice),
            None => session_workspace::launch::local_options(&tab.saved, &config),
        };
        self.restart_local_tab(tab_id, options, window, cx);
    }

    /// Opens the fallback shell in the failed tab, keeping its slot.
    pub(in crate::app::window) fn restart_local_tab_with(
        &mut self,
        tab_id: usize,
        choice: LocalShellChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = session_workspace::launch::local_options_for_choice(&choice);
        self.restart_local_tab(tab_id, options, window, cx);
    }

    /// Replaces the tab's session with a fresh local generation.
    ///
    /// The tab, its card and its split slot stay; only the terminal behind
    /// them is rebuilt. A shell that still cannot start leaves its reason in
    /// the tab's scoped state, which is what the bar shows next.
    pub(in crate::app::window) fn restart_local_tab(
        &mut self,
        tab_id: usize,
        options: Result<PtyConnectionOptions, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_id) else {
            return;
        };
        let Some(binding) = tab.binding.clone() else {
            return;
        };
        let palette = self.tab_palette(&tab.saved, cx);
        let options = match options {
            Ok(options) => options,
            Err(reason) => {
                let session_nonce = binding.scoped_state().session_nonce();
                binding.set_start_error(session_nonce, Some(reason));
                if binding.local_has_exited() {
                    binding.set_waiting_for_local_restart(session_nonce, true);
                }
                cx.notify();
                return;
            }
        };
        let kind = GenerationKind::Local {
            shell: options.terminal_shell.clone(),
            custom_path: options.terminal_shell_custom_path.clone(),
        };
        let binding = self.factory.sessions.open_with_history(
            format!("gpui-{tab_id}"),
            options,
            INITIAL_GRID,
            INITIAL_CELL,
            palette,
            SessionReplay::default(),
        );
        if binding.session().is_none() && binding.local_has_exited() {
            let session_nonce = binding.scoped_state().session_nonce();
            binding.set_waiting_for_local_restart(session_nonce, true);
        }
        if !self.install_generation(tab_id, binding, kind, Some(window), cx) {
            cx.notify();
        } else {
            self.review_startup_commands(tab_id, window, cx);
        }
    }

    /// Opens Settings, where the failed shell can be corrected.
    ///
    /// The page owns the Local Shells editor and the section it shows, so the
    /// bar hands the user over to it rather than keeping a second copy of the
    /// editor in the pane.
    fn edit_failed_local_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    /// Translates one label of the bar, falling back to its catalogue key.
    fn failed_bar_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the local shell alert: {error}");
            key.as_str().to_string()
        })
    }
}

/// The user's own shell this failed tab started, when it starts one.
fn failed_own_shell(tab: &WindowTab, config: &AppConfig) -> Option<LocalShell> {
    let id = tab
        .saved
        .connection
        .as_ref()?
        .saved_field("terminalShellId")?
        .as_str()?;
    config
        .local_shells
        .iter()
        .find(|shell| shell.id == id)
        .cloned()
}
