//! The alert a local pane shows after its shell ran and then ended.
//!
//! Unlike a shell that could not start, this tab had a working shell and
//! scrollback the user may still need. The pane floats a bar that keeps the
//! tab and its split slot in place, names the shell or WSL session that ended,
//! says where a restart will open, and offers an explicit Restart or Close.
//! Nothing reconnects on a key press, because an accidental restart would lose
//! the scrollback the user was reading.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::workspace::tab::{TabConnection, TerminalShellType};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::tokens::gpui::hsla;

use crate::locale::Locale;
use crate::terminal_demo::window::Prototype;

/// The ended shell alert's root, which the tests read back.
pub(in crate::terminal_demo::window) const EXITED_BAR_ID: &str = "local-shell-exited-bar";
/// The action that restarts the same shell in its last directory.
pub(in crate::terminal_demo::window) const EXITED_RESTART_ID: &str = "local-shell-exited-restart";
/// The action that closes the ended tab.
pub(in crate::terminal_demo::window) const EXITED_CLOSE_ID: &str = "local-shell-exited-close";

/// The widest the bar grows before its text truncates.
const BAR_MAX_WIDTH: f32 = 560.0;
/// The widest the detail text grows before it truncates.
const DETAIL_MAX_WIDTH: f32 = 360.0;

/// The title and supporting line the ended shell bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::terminal_demo::window) struct LocalShellExitedContent {
    /// The line naming what ended.
    pub(in crate::terminal_demo::window) title: String,
    /// The line saying where a restart starts, or why it failed.
    pub(in crate::terminal_demo::window) detail: String,
}

impl Prototype {
    /// The floating alert a local pane shows after its shell ended.
    ///
    /// Returns `None` before the shell ever ran, for a failed start that has
    /// its own alert, and for an SSH or serial pane.
    pub(in crate::terminal_demo::window) fn local_shell_exited_bar(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let content = self.local_shell_exited_content(tab_id, cx)?;
        let tab = self.tabs.get(tab_id)?;
        let binding = tab.binding.as_ref()?;
        let failed = binding.scoped_state().start_error().is_some();
        let theme = self.ui.theme;
        let colors = theme.colors;
        let accent = if failed {
            hsla(colors.destructive, 1.0)
        } else {
            hsla(colors.warning, 1.0)
        };
        let border = if failed {
            hsla(colors.destructive, 0.4)
        } else {
            hsla(colors.warning, 0.4)
        };
        let restart_label = self.bar_text(cx, keys::connection::LOCAL_SHELL_EXITED_RESTART);
        let close_label = self.bar_text(cx, keys::connection::LOCAL_SHELL_EXITED_CLOSE);
        let title = content.title;
        let detail = content.detail;
        Some(
            div()
                .id(EXITED_BAR_ID)
                .debug_selector(|| EXITED_BAR_ID.to_string())
                .absolute()
                .bottom(px(16.0))
                .left(px(0.0))
                .right(px(0.0))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id(("local-shell-exited-card", tab_id))
                        .max_w(px(BAR_MAX_WIDTH))
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(12.0))
                        .gap_y(px(8.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(border)
                        .bg(hsla(colors.background, 0.97))
                        .p(px(8.0))
                        .pl(px(12.0))
                        .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(icon(TRIANGLE_ALERT, accent, 16.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .id("local-shell-exited-title")
                                                .aria_label(title.clone())
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight(600.0))
                                                .text_color(hsla(colors.foreground, 1.0))
                                                .child(title),
                                        )
                                        .child(
                                            div()
                                                .id("local-shell-exited-detail")
                                                .aria_label(detail.clone())
                                                .max_w(px(DETAIL_MAX_WIDTH))
                                                .truncate()
                                                .text_size(px(10.0))
                                                .text_color(hsla(colors.muted_foreground, 1.0))
                                                .child(detail),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    button(
                                        EXITED_RESTART_ID,
                                        restart_label.clone(),
                                        Variant::Default,
                                        ButtonSize::Xs,
                                        ButtonState::default(),
                                        theme,
                                    )
                                    .debug_selector(|| EXITED_RESTART_ID.to_string())
                                    .role(Role::Button)
                                    .aria_label(restart_label)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.restart_exited_local_tab(tab_id, window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    button(
                                        EXITED_CLOSE_ID,
                                        close_label.clone(),
                                        Variant::Outline,
                                        ButtonSize::Xs,
                                        ButtonState::default(),
                                        theme,
                                    )
                                    .debug_selector(|| EXITED_CLOSE_ID.to_string())
                                    .role(Role::Button)
                                    .aria_label(close_label)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.close_tab(tab_id, window, cx);
                                        },
                                    )),
                                ),
                        ),
                ),
        )
    }

    /// The copy the ended shell bar shows for a tab, when it shows the bar.
    pub(in crate::terminal_demo::window) fn local_shell_exited_content(
        &self,
        tab_id: usize,
        cx: &App,
    ) -> Option<LocalShellExitedContent> {
        let tab = self.tabs.get(tab_id)?;
        let binding = tab.binding.as_ref().filter(|binding| {
            !binding.is_ssh() && !binding.is_serial() && binding.local_has_exited()
        })?;
        let scoped = binding.scoped_state();
        let connection = tab.saved.connection.as_ref();
        let cwd = connection.and_then(|connection| connection.cwd.as_deref());
        Some(local_shell_exited_copy(
            self.ui.locale.read(cx),
            connection,
            tab.saved.shell_name.as_deref(),
            cwd,
            self.home_directory.as_deref(),
            scoped.start_error(),
        ))
    }

    /// Restarts the ended shell with its saved shell, WSL distro and cwd.
    ///
    /// The options come from the saved tab through the same local launch path
    /// a restored tab uses, so the directory the shell last reported stays the
    /// place it starts again.
    pub(in crate::terminal_demo::window) fn restart_exited_local_tab(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(tab_id) else {
            return;
        };
        let saved = tab.saved.clone();
        let config = self.factory.config.read(cx).config().clone();
        let options =
            crate::terminal_demo::window::session_workspace::launch::local_options(&saved, &config);
        self.restart_local_tab(tab_id, options, window, cx);
    }

    /// Translates one label of the bar, falling back to its catalogue key.
    fn bar_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the ended shell alert: {error}");
            key.as_str().to_string()
        })
    }
}

/// Builds the title and detail for a local shell that ended.
pub(in crate::terminal_demo::window) fn local_shell_exited_copy(
    locale: &Locale,
    connection: Option<&TabConnection>,
    shell_name: Option<&str>,
    cwd: Option<&str>,
    home: Option<&str>,
    start_error: Option<&str>,
) -> LocalShellExitedContent {
    let wsl =
        connection.and_then(|connection| connection.terminal_shell) == Some(TerminalShellType::Wsl);
    let title = if wsl {
        text(locale, keys::connection::LOCAL_SHELL_WSL_DISCONNECTED)
    } else {
        match shell_name.map(str::trim).filter(|name| !name.is_empty()) {
            Some(shell) => translated(
                locale,
                keys::connection::LOCAL_SHELL_EXITED_TITLE_NAMED,
                &[("shell", ArgumentValue::Text(shell))],
            ),
            None => text(locale, keys::connection::LOCAL_SHELL_EXITED_TITLE),
        }
    };
    let cwd = cwd.map(str::trim).filter(|cwd| !cwd.is_empty());
    let detail = match start_error.filter(|error| !error.trim().is_empty()) {
        Some(error) => error.to_string(),
        None if wsl => wsl_restart_detail(locale, connection, cwd, home),
        None => local_restart_detail(locale, cwd, home),
    };
    LocalShellExitedContent { title, detail }
}

/// The detail for a local shell that is not WSL.
fn local_restart_detail(locale: &Locale, cwd: Option<&str>, home: Option<&str>) -> String {
    let Some(cwd) = cwd else {
        return text(locale, keys::connection::LOCAL_SHELL_EXITED_RESTART_HOME);
    };
    let display = display_path(cwd, home);
    if checkable_host_path(cwd) && !std::path::Path::new(cwd).is_dir() {
        return translated(
            locale,
            keys::connection::LOCAL_SHELL_EXITED_CWD_GONE,
            &[("cwd", ArgumentValue::Text(&display))],
        );
    }
    translated(
        locale,
        keys::connection::LOCAL_SHELL_EXITED_RESTART_IN,
        &[("cwd", ArgumentValue::Text(&display))],
    )
}

/// The detail for a WSL shell, whose last cwd is a Linux path.
fn wsl_restart_detail(
    locale: &Locale,
    connection: Option<&TabConnection>,
    cwd: Option<&str>,
    home: Option<&str>,
) -> String {
    let distro = connection
        .and_then(|connection| connection.terminal_shell_wsl_distro.as_deref())
        .map(str::trim)
        .filter(|distro| !distro.is_empty());
    match (distro, cwd) {
        (Some(distro), Some(cwd)) => {
            let display = display_path(cwd, home);
            translated(
                locale,
                keys::connection::LOCAL_SHELL_WSL_RESTART_CWD_DISTRO,
                &[
                    ("distro", ArgumentValue::Text(distro)),
                    ("cwd", ArgumentValue::Text(&display)),
                ],
            )
        }
        (Some(distro), None) => translated(
            locale,
            keys::connection::LOCAL_SHELL_WSL_RESTART_HOME_DISTRO,
            &[("distro", ArgumentValue::Text(distro))],
        ),
        (None, Some(cwd)) => {
            let display = display_path(cwd, home);
            translated(
                locale,
                keys::connection::LOCAL_SHELL_EXITED_RESTART_IN,
                &[("cwd", ArgumentValue::Text(&display))],
            )
        }
        (None, None) => text(locale, keys::connection::LOCAL_SHELL_WSL_RESTART_HOME),
    }
}

/// Whether `cwd` is a path this host can check on its own filesystem.
///
/// A WSL Linux path such as `/home/me/proj` is absolute on Unix but not a
/// Windows host path, so the caller skips the check for WSL tabs entirely.
fn checkable_host_path(cwd: &str) -> bool {
    #[cfg(windows)]
    {
        let bytes = cwd.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'\\' | b'/');
        drive || cwd.starts_with("\\\\")
    }
    #[cfg(not(windows))]
    {
        std::path::Path::new(cwd).is_absolute()
    }
}

/// Shows the home directory as `~` when the path sits inside it.
fn display_path(cwd: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(str::trim).filter(|home| !home.is_empty()) else {
        return cwd.to_string();
    };
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return cwd.to_string();
    }
    if cwd == home {
        return "~".to_string();
    }
    if let Some(rest) = cwd.strip_prefix(home)
        && (rest.starts_with('/') || rest.starts_with('\\'))
    {
        return format!("~{rest}");
    }
    cwd.to_string()
}

/// Translates a plain label, falling back to its catalogue key.
fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate the ended shell alert: {error}");
        key.as_str().to_string()
    })
}

/// Translates a template with arguments, falling back to its catalogue key.
fn translated(
    locale: &Locale,
    key: TranslationKey,
    arguments: &[(&str, ArgumentValue<'_>)],
) -> String {
    locale
        .translate(TranslationRequest::new(key).arguments(arguments))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the ended shell alert: {error}");
            key.as_str().to_string()
        })
}
