//! The row context menu: its entity, its localized rows and the actions they
//! run, from `src/components/SftpDrawer/SftpEntryContextMenu.tsx`.
//!
//! The menu is mounted at the window root by [`super::panel::SftpDrawerView::overlay`],
//! because a drawer is only a few hundred pixels wide and a menu opened near
//! its edge would otherwise be clipped by the drawer's own bounds. The
//! controller still owns the menu's opening state, so a finished action, an
//! outside click and a tab switch all close the same thing.

use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Styled, Window, div,
};
use tterm_core::i18n::keys;
use tterm_ui::components::context_menu::{ContextMenu, MenuAction};
use tterm_ui::tokens::theme::Theme;

use super::dialog_state::SftpContextMenuState;
use super::panel::SftpDrawerView;
use super::state::SftpStatusNotice;

/// The row that copies the clicked entry's full remote path.
pub(super) const COPY_PATH_ACTION: &str = "copy-path";
/// The row that downloads the menu's target entries.
pub(super) const DOWNLOAD_ACTION: &str = "download";
/// The row that opens the rename prompt.
pub(super) const RENAME_ACTION: &str = "rename";
/// The row that opens the permission editor.
pub(super) const PERMISSIONS_ACTION: &str = "permissions";
/// The row that opens the delete confirmation.
pub(super) const DELETE_ACTION: &str = "delete";

/// What one menu should show: its identity, its anchor and its rows.
pub(super) struct MenuRequest {
    /// A unique id for the menu entity, which also names its debug rows.
    pub(super) id: String,
    /// The click that opened it, in window coordinates.
    pub(super) origin: (f32, f32),
    /// The translated rows, in display order.
    pub(super) actions: Vec<MenuAction>,
}

/// The window's open entry menu, if any.
pub(super) struct SftpEntryMenu {
    theme: Theme,
    menu: Option<Entity<ContextMenu>>,
    opens: u64,
}

impl SftpEntryMenu {
    /// A closed menu for the drawer's current palette.
    pub(super) fn new(theme: Theme) -> Self {
        Self {
            theme,
            menu: None,
            opens: 0,
        }
    }

    /// A fresh entity id, so replacing a menu never reuses its rows.
    fn next_id(&mut self) -> String {
        self.opens = self.opens.wrapping_add(1);
        format!("sftp-entry-menu-{}", self.opens)
    }

    /// Replaces the palette, including one menu that is already open.
    pub(super) fn set_theme(&mut self, theme: Theme, cx: &mut Context<SftpDrawerView>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
        }
    }

    /// Whether a menu is on screen.
    pub(super) fn is_open(&self, cx: &App) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_open())
    }

    /// Opens `request`, replacing a menu that is already showing.
    ///
    /// The callbacks run after the menu closes: `on_action` while the controller
    /// still names the row the menu was opened on, and `on_close` once no
    /// replacement menu has taken its place.
    pub(super) fn open(
        &mut self,
        request: MenuRequest,
        on_action: impl Fn(&str, &mut Window, &mut App) + 'static,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<SftpDrawerView>,
    ) {
        if let Some(previous) = self.menu.take() {
            previous.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
        let theme = self.theme;
        let menu = cx.new(|cx| {
            ContextMenu::new(
                request.id,
                request.origin,
                request.actions,
                theme,
                window,
                cx,
            )
            .on_action(on_action)
            .on_close(on_close)
        });
        self.menu = Some(menu);
        cx.notify();
    }

    /// Closes the menu and restores the focus it took.
    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<SftpDrawerView>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
    }

    /// Drops the menu entity once its close callback has run.
    ///
    /// A menu that was replaced by a newer one stays on screen; only the slot
    /// that still holds the closed menu is cleared.
    pub(super) fn clear_closed(&mut self, cx: &App) {
        if self.menu.is_some() && !self.is_open(cx) {
            self.menu = None;
        }
    }

    /// The menu as a window-level element, while it is open.
    ///
    /// The layer is window-sized so the deferred menu inside it is laid out
    /// against real bounds; a zero-sized parent leaves it unpainted.
    pub(super) fn render(&self) -> Option<AnyElement> {
        Some(
            div()
                .id("sftp-menu-layer")
                .debug_selector(|| "sftp-menu-layer".to_string())
                .absolute()
                .inset_0()
                .child(self.menu.clone()?)
                .into_any_element(),
        )
    }
}

impl SftpDrawerView {
    /// Opens the row menu at `position` for the entry at `path`.
    ///
    /// A row that is already part of the selection keeps the selection, so the
    /// menu's Delete removes every selected row; a row outside it becomes the
    /// menu's only target, exactly as the WebView's menu decides.
    pub(super) fn open_context_menu(
        &mut self,
        path: &str,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<SftpDrawerView>,
    ) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let state = SftpContextMenuState {
            x: position.x.into(),
            y: position.y.into(),
            entry_path: path.to_owned(),
        };
        self.controller.open_context_menu(&tab_id, state.clone());
        let (count, deleting, is_dir) = self
            .controller
            .with_state(&tab_id, |state| {
                (
                    state.selection.context_selection_count(Some(path)),
                    state.is_deleting,
                    state
                        .visible_entries
                        .iter()
                        .find(|entry| entry.path == path)
                        .is_some_and(|entry| entry.is_dir),
                )
            })
            .unwrap_or((0, false, false));
        let actions = self.menu_actions(count, deleting, is_dir, cx);
        let id = self.menu.next_id();
        let action_view = cx.entity().downgrade();
        let close_view = cx.entity().downgrade();
        let controller = Arc::clone(&self.controller);
        let closed_tab = tab_id.clone();
        let origin = (state.x, state.y);
        let on_action = move |action: &str, window: &mut Window, cx: &mut App| {
            let _ = action_view.update(cx, |view, cx| {
                view.handle_menu_action(action, window, cx);
            });
        };
        let on_close = move |_: &mut Window, cx: &mut App| {
            let _ = close_view.update(cx, |view, cx| {
                if view
                    .menu
                    .menu
                    .as_ref()
                    .is_some_and(|menu| !menu.read(cx).is_open())
                {
                    controller.close_context_menu(&closed_tab);
                    view.menu.clear_closed(cx);
                }
            });
        };
        self.menu.open(
            MenuRequest {
                id,
                origin,
                actions,
            },
            on_action,
            on_close,
            window,
            cx,
        );
        cx.notify();
        true
    }

    /// Runs one row of the entry menu.
    fn handle_menu_action(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            COPY_PATH_ACTION => self.copy_context_path(cx),
            DOWNLOAD_ACTION => {
                self.open_download_picker(window, cx);
            }
            RENAME_ACTION => {
                self.open_rename_dialog(window, cx);
            }
            PERMISSIONS_ACTION => {
                self.open_permissions_dialog(window, cx);
            }
            DELETE_ACTION => {
                self.open_delete_dialog(window, cx);
            }
            _ => {}
        }
    }

    /// Opens the picker for the menu's target entries, then downloads them.
    fn open_download_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let targets = self
            .controller
            .with_state(&tab_id, |state| state.target_entries())
            .unwrap_or_default();
        self.download_targets(targets, window, cx);
    }

    /// The rows the menu offers for a target of `count` entries.
    fn menu_actions(
        &self,
        count: usize,
        deleting: bool,
        is_dir: bool,
        cx: &App,
    ) -> Vec<MenuAction> {
        let copy_path = self.text(cx, keys::sftp::COPY_PATH);
        let download_key = match (count, is_dir) {
            (0, _) => keys::sftp::DOWNLOAD,
            (1, true) => keys::sftp::DOWNLOAD_FOLDER,
            (1, false) => keys::sftp::DOWNLOAD,
            _ => keys::sftp::DOWNLOAD_SELECTED,
        };
        let download = self.text(cx, download_key);
        let rename = self.text(cx, keys::sftp::RENAME);
        let permissions = self.text(cx, keys::sftp::PERMISSIONS);
        let delete = self.text(cx, keys::sftp::DELETE);
        vec![
            MenuAction {
                label: copy_path.into(),
                action: COPY_PATH_ACTION.into(),
                icon: None,
                separator: false,
                disabled: false,
                shortcut: None,
            },
            MenuAction {
                label: download.into(),
                action: DOWNLOAD_ACTION.into(),
                icon: None,
                separator: false,
                disabled: count == 0,
                shortcut: None,
            },
            MenuAction {
                label: rename.into(),
                action: RENAME_ACTION.into(),
                icon: None,
                separator: false,
                disabled: count != 1,
                shortcut: None,
            },
            MenuAction {
                label: permissions.into(),
                action: PERMISSIONS_ACTION.into(),
                icon: None,
                separator: false,
                disabled: count == 0,
                shortcut: None,
            },
            MenuAction {
                label: "".into(),
                action: "".into(),
                icon: None,
                separator: true,
                disabled: false,
                shortcut: None,
            },
            MenuAction {
                label: delete.into(),
                action: DELETE_ACTION.into(),
                icon: None,
                separator: false,
                disabled: deleting,
                shortcut: None,
            },
        ]
    }

    /// Writes the clicked entry's full remote path to the clipboard.
    fn copy_context_path(&mut self, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let path = self
            .controller
            .with_state(&tab_id, |state| {
                state
                    .context_menu
                    .as_ref()
                    .map(|menu| menu.entry_path.clone())
                    .or_else(|| state.selected_path().map(str::to_owned))
            })
            .flatten();
        let Some(path) = path else {
            return;
        };
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path));
        let message = self.text(cx, keys::sftp::COPY_PATH_SUCCESS);
        self.controller
            .set_status_notice(&tab_id, Some(SftpStatusNotice::info(message)));
        cx.notify();
    }
}
