//! What one open pane menu's rows act on.
//!
//! A menu the workspace drew knows its tab, so its rows reach the pane
//! actions, the command library, the save dialog and the toast stack. A menu
//! drawn without a workspace — the standalone menu tests draw one — acts on
//! its view alone, which is why the clipboard, link, reset, clear and
//! highlight rows work in both cases.

use gpui_kit::{App, ClipboardItem, Context, WeakEntity, Window};
use tterm_core::workspace::tab::ConnectionType;
use tterm_terminal_view::view::TerminalView;

use super::LinkOpener;
use super::rows::{
    AGENT_INTEGRATION, CLEAR_HISTORY, COPY, COPY_COMMAND_OUTPUT, COPY_LINK, FIND, MenuShortcuts,
    OPEN_LINK, PASTE, RESET_TERMINAL, SAVE, SAVE_CONTENTS, TOGGLE_COMPOSER,
    TOGGLE_KEYWORD_HIGHLIGHT, ZMODEM_RECEIVE, ZMODEM_SEND,
};
use crate::app::window::Prototype;
use crate::app::window::remote::zmodem::ZmodemManualDirection;

/// The tab a menu belongs to, when the workspace drew it.
#[derive(Clone)]
pub(super) struct WorkspaceHost {
    root: WeakEntity<Prototype>,
    tab: usize,
    is_ssh: bool,
}

impl WorkspaceHost {
    /// A host for the pane `tab`, whose session may be SSH.
    pub(super) fn new(root: WeakEntity<Prototype>, tab: usize, is_ssh: bool) -> Self {
        Self { root, tab, is_ssh }
    }

    /// Whether the tab is an SSH session.
    pub(super) fn is_ssh(&self) -> bool {
        self.is_ssh
    }

    /// Follows a generation change, which may turn the tab into an SSH one.
    pub(super) fn set_ssh(&mut self, is_ssh: bool) {
        self.is_ssh = is_ssh;
    }

    /// Whether the tab is a serial session, which has a send bar of its own.
    pub(super) fn is_serial(&self, cx: &App) -> bool {
        self.read(cx, |prototype, _| {
            prototype
                .tabs
                .get(self.tab)
                .and_then(|tab| tab.saved.connection.as_ref())
                .is_some_and(|connection| {
                    connection.connection_type == Some(ConnectionType::Serial)
                })
        })
        .unwrap_or(false)
    }

    /// Whether this transport lacks in-band file transfer.
    pub(super) fn lacks_zmodem(&self, cx: &App) -> bool {
        self.read(cx, |prototype, _| {
            prototype
                .tabs
                .get(self.tab)
                .and_then(|tab| tab.saved.connection.as_ref())
                .and_then(|connection| connection.connection_type)
                .is_some_and(|kind| !kind.capabilities().zmodem)
        })
        .unwrap_or(false)
    }

    /// Whether the compose bar is on screen.
    pub(super) fn composer_open(&self, cx: &App) -> bool {
        self.read(cx, |prototype, cx| {
            prototype.command_composer_dock(cx).is_some()
        })
        .unwrap_or(false)
    }

    /// The chords this window's keymap shows beside the rows.
    pub(super) fn shortcuts(&self, cx: &App) -> MenuShortcuts {
        self.read(cx, |prototype, _| {
            MenuShortcuts::read(&prototype.factory.keymap)
        })
        .unwrap_or_default()
    }

    /// Closes the SFTP drawer over the clicked pane, as the WebView does.
    ///
    /// The drawer covers the pane, so a menu opened under it would be hidden.
    pub(super) fn close_sftp_drawer(&self, window: &mut Window, cx: &mut App) {
        let _ = self.root.update(cx, |prototype, cx| {
            if prototype.sftp_drawer_open_for(self.tab, cx) {
                prototype.close_active_sftp(window, cx);
            }
        });
    }

    /// Reads from the window root, when it still exists.
    fn read<R>(&self, cx: &App, run: impl FnOnce(&Prototype, &App) -> R) -> Option<R> {
        self.root.read_with(cx, run).ok()
    }

    /// Runs against the window root, when it still exists.
    fn update<R>(
        &self,
        cx: &mut App,
        run: impl FnOnce(&mut Prototype, &mut Context<Prototype>) -> R,
    ) -> Option<R> {
        self.root.update(cx, run).ok()
    }

    /// Runs against the window root with the window the menu was opened in.
    fn update_in<R>(
        &self,
        window: &mut Window,
        cx: &mut App,
        run: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> Option<R> {
        self.root
            .update(cx, |prototype, cx| run(prototype, window, cx))
            .ok()
    }
}

/// Everything one open menu's rows act on.
pub(super) struct MenuTargets {
    view: WeakEntity<TerminalView>,
    host: Option<WorkspaceHost>,
    opener: LinkOpener,
    link_uri: Option<String>,
    /// The text selected when the menu opened, which Save Selected Command
    /// saves even if the selection changes while the menu is on screen.
    selection: Option<String>,
}

impl MenuTargets {
    /// Creates the targets of one menu.
    pub(super) fn new(
        view: WeakEntity<TerminalView>,
        host: Option<WorkspaceHost>,
        opener: LinkOpener,
        link_uri: Option<String>,
        selection: Option<String>,
    ) -> Self {
        Self {
            view,
            host,
            opener,
            link_uri,
            selection,
        }
    }

    /// Runs one activated row.
    pub(super) fn run(&self, action: &str, window: &mut Window, cx: &mut App) {
        match action {
            OPEN_LINK => self.open_link(window, cx),
            COPY_LINK => self.copy_link(cx),
            COPY => self.on_view(cx, |view, cx| {
                view.copy_selection(cx);
            }),
            PASTE => self.paste(window, cx),
            COPY_COMMAND_OUTPUT => self.copy_command_output(cx),
            SAVE => self.save_selected_command(window, cx),
            FIND => self.find_in_command_library(window, cx),
            TOGGLE_COMPOSER => self.toggle_composer(window, cx),
            ZMODEM_SEND => self.arm_zmodem_manual_detect(ZmodemManualDirection::Send, cx),
            ZMODEM_RECEIVE => self.arm_zmodem_manual_detect(ZmodemManualDirection::Receive, cx),
            SAVE_CONTENTS => self.save_contents(window, cx),
            AGENT_INTEGRATION => self.open_agent_integration(window, cx),
            TOGGLE_KEYWORD_HIGHLIGHT => self.toggle_keyword_highlight(cx),
            RESET_TERMINAL => self.reset_terminal(window, cx),
            CLEAR_HISTORY => self.clear_history(window, cx),
            _ => {}
        }
    }

    /// Hands the link the click resolved to the platform opener.
    fn open_link(&self, window: &mut Window, cx: &mut App) {
        if let Some(uri) = &self.link_uri {
            (self.opener)(uri.clone(), window, cx);
        }
    }

    /// Writes the link the click resolved to the clipboard.
    fn copy_link(&self, cx: &mut App) {
        if let Some(uri) = &self.link_uri {
            cx.write_to_clipboard(ClipboardItem::new_string(uri.clone()));
        }
    }

    /// Pastes through the pane's gate, which is also the keyboard's path.
    fn paste(&self, window: &mut Window, cx: &mut App) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        view.update(cx, |view, cx| view.paste_from_clipboard(window, cx));
    }

    /// Selects and copies the last finished command's output.
    fn copy_command_output(&self, cx: &mut App) {
        if let Some(host) = &self.host {
            host.update(cx, |prototype, cx| {
                prototype.copy_last_command_output(host.tab, cx);
            });
            return;
        }
        // A menu without a window host has no toast stack, so an empty output
        // only leaves the clipboard alone.
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let model = view.read(cx).model();
        let Some(text) = model.last_command_output_text() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        model.select_last_command_output();
        view.update(cx, |view, cx| view.refresh_view(cx));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Opens the library's editor over the command the menu was opened on.
    fn save_selected_command(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = &self.host else {
            return;
        };
        host.update_in(window, cx, |prototype, window, cx| {
            prototype.save_selected_command(host.tab, self.selection.clone(), window, cx);
        });
    }

    /// Opens the command library, searching for the selected text.
    fn find_in_command_library(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = &self.host else {
            return;
        };
        let query = self
            .selection
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        host.update_in(window, cx, |prototype, window, cx| {
            prototype.find_in_command_library(query, window, cx);
        });
    }

    /// Shows or hides the compose bar.
    fn toggle_composer(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = &self.host else {
            return;
        };
        host.update_in(window, cx, |prototype, window, cx| {
            prototype.toggle_command_composer(window, cx);
        });
    }

    /// Arms ZMODEM detection for this pane's next `rz`/`sz` invite.
    ///
    /// The window owns the session lookup and the toast, so a menu without a
    /// workspace has nothing to arm.
    fn arm_zmodem_manual_detect(&self, direction: ZmodemManualDirection, cx: &mut App) {
        let Some(host) = &self.host else {
            return;
        };
        host.update(cx, |prototype, cx| {
            prototype.arm_zmodem_manual_detect(host.tab, direction, cx);
        });
    }

    /// Saves the pane's text to a file the user picks.
    fn save_contents(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = &self.host else {
            return;
        };
        host.update_in(window, cx, |prototype, window, cx| {
            prototype.save_terminal_contents(host.tab, window, cx);
        });
    }

    /// Opens the remote-agent dialog for the tab's SSH host.
    fn open_agent_integration(&self, window: &mut Window, cx: &mut App) {
        let Some(host) = self.host.as_ref().filter(|host| host.is_ssh()) else {
            return;
        };
        host.update_in(window, cx, |prototype, window, cx| {
            prototype.open_remote_agent_dialog(host.tab, window, cx);
        });
    }

    /// Pauses or resumes the clicked pane's keyword highlighting.
    fn toggle_keyword_highlight(&self, cx: &mut App) {
        if let Some(host) = &self.host {
            host.update(cx, |prototype, cx| {
                prototype.toggle_tab_keyword_highlight(host.tab, cx);
            });
            return;
        }
        self.on_view(cx, |view, cx| {
            let paused = !view.is_keyword_highlight_paused();
            view.set_keyword_highlight_paused(paused, cx);
        });
    }

    /// Soft-resets the pane, then reports or asks the shell to redraw.
    fn reset_terminal(&self, window: &mut Window, cx: &mut App) {
        if let Some(host) = &self.host {
            host.update_in(window, cx, |prototype, window, cx| {
                prototype.reset_terminal(host.tab, window, cx);
            });
            return;
        }
        // Without a window host there is no console to reset and no toast to
        // report through, so the pane takes the soft reset alone.
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let model = view.read(cx).model();
        model.soft_reset();
        view.update(cx, |view, cx| view.refresh_view(cx));
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    /// Clears the pane's scrollback, screen and command marks.
    fn clear_history(&self, window: &mut Window, cx: &mut App) {
        if let Some(host) = &self.host {
            host.update_in(window, cx, |prototype, window, cx| {
                prototype.clear_terminal_history(host.tab, window, cx);
            });
            return;
        }
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let model = view.read(cx).model();
        model.clear_history();
        view.update(cx, |view, cx| view.clear(cx));
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    /// Runs `run` against the pane's view, when it still exists.
    fn on_view(
        &self,
        cx: &mut App,
        run: impl FnOnce(&mut TerminalView, &mut Context<TerminalView>),
    ) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        view.update(cx, run);
    }
}
