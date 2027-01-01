//! The terminal pane's context menu.
//!
//! The view only reports a right-click and the link under it. This controller
//! owns the menu entity, its localized labels and the activated rows, so every
//! menu acts on the pane that was clicked. It mirrors
//! `useTerminalContextMenu.ts`: the same rows, the same order, the same
//! chords and the same disabled rules.
//!
//! A menu the workspace drew knows its tab through a [`WorkspaceHost`], so a
//! row can reach the pane actions, the command library, the save dialog and
//! the toast stack. A menu drawn without a workspace, as the standalone menu
//! tests draw one, acts on its view alone. Opening the menu over an SFTP
//! drawer closes the drawer first, because it would cover the menu.

use std::rc::Rc;

use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement, Render, WeakEntity, Window,
    div,
};
use tterm_terminal_view::view::TerminalView;
use tterm_terminal_view::view::context_menu::{ContextMenuHandler, ContextMenuRequest};
use tterm_ui::components::context_menu::ContextMenu;
use tterm_ui::tokens::theme::Theme;

use self::rows::{MenuShortcuts, MenuState};
use self::targets::{MenuTargets, WorkspaceHost};
use crate::app::window::Prototype;

mod rows;
mod targets;

#[cfg(test)]
mod tests;

/// Opens one URI the user asked for from the menu.
///
/// The window supplies it, so a menu built in a test records the call instead
/// of launching a browser.
pub(in crate::app::window) type LinkOpener = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// One pane's open menu and everything its rows act on.
pub(in crate::app::window) struct PaneContextMenu {
    theme: Theme,
    /// The platform opener behind the Open Link row.
    open_link: LinkOpener,
    /// The tab this pane belongs to, when the workspace drew it.
    host: Option<WorkspaceHost>,
    menu: Option<Entity<ContextMenu>>,
}

impl PaneContextMenu {
    /// Creates a closed menu for one pane.
    pub(in crate::app::window) fn new(theme: Theme, open_link: LinkOpener) -> Self {
        Self {
            theme,
            open_link,
            host: None,
            menu: None,
        }
    }

    /// Attaches the tab whose pane opened the menu.
    pub(in crate::app::window) fn with_workspace(
        mut self,
        root: WeakEntity<Prototype>,
        tab: usize,
        is_ssh: bool,
    ) -> Self {
        self.host = Some(WorkspaceHost::new(root, tab, is_ssh));
        self
    }

    /// Follows a generation change, which may turn the tab into an SSH one or
    /// back into a local one.
    pub(in crate::app::window) fn set_ssh(&mut self, is_ssh: bool) {
        if let Some(host) = &mut self.host
            && host.is_ssh() != is_ssh
        {
            host.set_ssh(is_ssh);
        }
    }

    /// Replaces the palette, including one menu that is already open.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
        }
        cx.notify();
    }

    /// Opens the menu at the click and replaces one this pane already shows.
    ///
    /// A missing target means the pane closed between the click and the
    /// request, so there is nothing to act on and no menu to show. The menu
    /// itself opens once the pane's own update has finished, because the
    /// right-click handler runs while the pane is still being updated and its
    /// selection and highlight state cannot be read then.
    pub(in crate::app::window) fn open(
        &mut self,
        request: ContextMenuRequest,
        target: WeakEntity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target.upgrade().is_none() {
            return;
        }
        let controller = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = controller.update(cx, |controller, cx| {
                controller.show(request, target, window, cx);
            });
        });
    }

    /// Opens the menu now that the pane's update has finished.
    fn show(
        &mut self,
        request: ContextMenuRequest,
        target: WeakEntity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = target.upgrade() else {
            return;
        };
        if let Some(previous) = self.menu.take() {
            previous.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
        // The drawer covers the pane it belongs to, so it would hide the menu
        // the click asked for.
        if let Some(host) = &self.host {
            host.close_sftp_drawer(window, cx);
        }
        let state = self.state(&target, cx);
        let actions = rows::rows(request.link_uri.as_deref(), &state, cx);
        let origin = (request.position.x.as_f32(), request.position.y.as_f32());
        let theme = self.theme;
        let id = format!("terminal-context-menu-{}", target.entity_id());
        let controller = cx.entity().downgrade();
        let targets = MenuTargets::new(
            target.downgrade(),
            self.host.clone(),
            Rc::clone(&self.open_link),
            request.link_uri,
            state.selection.clone(),
        );
        let menu = cx.new(|cx| {
            ContextMenu::new(id, origin, actions, theme, window, cx)
                .on_action(move |action, window, cx| targets.run(action, window, cx))
                .on_close(move |_, cx| {
                    let _ = controller.update(cx, |controller, cx| {
                        // A replacement menu may already be open; only clear
                        // the slot when the menu that closed is still ours.
                        if controller
                            .menu
                            .as_ref()
                            .is_some_and(|menu| !menu.read(cx).is_open())
                        {
                            controller.menu = None;
                            cx.notify();
                        }
                    });
                })
        });
        self.menu = Some(menu);
        cx.notify();
    }

    /// Whether this pane currently shows its menu.
    #[cfg(test)]
    pub(in crate::app::window) fn is_open(&self, cx: &App) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_open())
    }

    /// The facts the rows of this pane's menu depend on.
    ///
    /// They are read when the menu opens, so a frame that arrives while it is
    /// on screen cannot change what the click offered.
    fn state(&self, target: &Entity<TerminalView>, cx: &App) -> MenuState {
        let view = target.read(cx);
        MenuState {
            selection: view.selection_text().filter(|text| !text.is_empty()),
            has_command_output: view.model().has_last_command_output(),
            highlight_available: view.has_keyword_highlight(),
            highlight_paused: view.is_keyword_highlight_paused(),
            composer_open: self
                .host
                .as_ref()
                .is_some_and(|host| host.composer_open(cx)),
            is_ssh: self.host.as_ref().is_some_and(|host| host.is_ssh()),
            lacks_zmodem: self.host.as_ref().is_some_and(|host| host.lacks_zmodem(cx)),
            is_serial: self.host.as_ref().is_some_and(|host| host.is_serial(cx)),
            shortcuts: self.shortcuts(cx),
        }
    }

    /// The chords the window's keymap binds to this menu's rows.
    fn shortcuts(&self, cx: &App) -> MenuShortcuts {
        self.host
            .as_ref()
            .map(|host| host.shortcuts(cx))
            .unwrap_or_default()
    }
}

impl Render for PaneContextMenu {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.menu.clone())
    }
}

/// Connects one view's right-click to its pane's menu.
pub(in crate::app::window) fn view_handler(menu: Entity<PaneContextMenu>) -> ContextMenuHandler {
    Rc::new(move |request, window, cx| {
        let target = cx.entity().downgrade();
        menu.update(cx, |menu, cx| menu.open(request, target, window, cx));
    })
}
