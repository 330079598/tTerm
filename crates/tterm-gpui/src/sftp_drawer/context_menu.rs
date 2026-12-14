//! The row context menu: its entity, its localized rows and the actions they
//! run, from `src/components/SftpDrawer/SftpEntryContextMenu.tsx`.
//!
//! The menu is mounted at the window root by [`super::panel::SftpDrawerView::overlay`],
//! because a drawer is only a few hundred pixels wide and a menu opened near
//! its edge would otherwise be clipped by the drawer's own bounds. The
//! controller still owns the menu's opening state, so a finished action, an
//! outside click and a tab switch all close the same thing.
//!
//! The rows are the WebView's thirteen: what can be done with the file itself,
//! what can only be done with one file, what needs a selection, and the
//! deletion that ends the menu. Each row is only offered when the entry it was
//! opened on makes it meaningful.

use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, Styled, Window, div,
};
use tterm_core::external_editor::editor_display_name;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::external::OpenIn;
use tterm_core::sftp::view::archive::archive_format_of;
use tterm_ui::components::context_menu::{ContextMenu, MenuAction, MenuIcon};
use tterm_ui::tokens::theme::Theme;

use super::dialog_state::SftpContextMenuState;
use super::dialogs;
use super::panel::SftpDrawerView;
use super::state::SftpStatusNotice;

/// The row that copies the clicked entry's full remote path.
pub(super) const COPY_PATH_ACTION: &str = "copy-path";
/// The row that opens the folder holding a search result.
pub(super) const REVEAL_ACTION: &str = "reveal";
/// The row that writes `cd` into the terminal.
pub(super) const CD_ACTION: &str = "cd";
/// The row that downloads the menu's target entries.
pub(super) const DOWNLOAD_ACTION: &str = "download";
/// The row that opens the compress prompt.
pub(super) const COMPRESS_ACTION: &str = "compress";
/// The row that opens the extract prompt for one archive.
pub(super) const EXTRACT_ACTION: &str = "extract";
/// The row that opens the file in the built-in editor.
pub(super) const EDIT_ACTION: &str = "edit";
/// The row that opens the file in the configured external editor.
pub(super) const OPEN_EDITOR_ACTION: &str = "open-editor";
/// The row that opens the file in its default program.
pub(super) const OPEN_DEFAULT_ACTION: &str = "open-default";
/// The row that asks which program should open the file.
pub(super) const OPEN_WITH_ACTION: &str = "open-with";
/// The row that opens the rename prompt.
pub(super) const RENAME_ACTION: &str = "rename";
/// The row that opens the permission editor.
pub(super) const PERMISSIONS_ACTION: &str = "permissions";
/// The row that opens the delete confirmation.
pub(super) const DELETE_ACTION: &str = "delete";

/// What the menu offers for the entry it was opened on.
pub(super) struct MenuTargets {
    /// How many entries the menu's actions act on.
    count: usize,
    /// Whether a deletion is already running.
    deleting: bool,
    /// Whether the clicked entry is a folder.
    is_dir: bool,
    /// Whether the clicked entry names an archive this window can unpack.
    can_extract: bool,
    /// Whether the rows are a search of subfolders, whose matches can be
    /// shown in the folder they sit in.
    can_reveal: bool,
    /// Whether the drawer has a terminal to change directory in.
    can_cd: bool,
}

impl MenuTargets {
    /// Whether one file is the target, which the rows that open it need.
    fn one_file(&self) -> bool {
        self.count == 1 && !self.is_dir
    }
}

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
        let can_cd = self.can_cd();
        let targets = self
            .controller
            .with_state(&tab_id, |state| {
                let entry = state
                    .visible_entries
                    .iter()
                    .find(|entry| entry.path == path);
                MenuTargets {
                    count: state.selection.context_selection_count(Some(path)),
                    deleting: state.is_deleting,
                    is_dir: entry.is_some_and(|entry| entry.is_dir),
                    can_extract: entry.is_some_and(|entry| archive_format_of(entry).is_some()),
                    can_reveal: state.search.recursive.is_some(),
                    can_cd,
                }
            })
            .unwrap_or(MenuTargets {
                count: 0,
                deleting: false,
                is_dir: false,
                can_extract: false,
                can_reveal: false,
                can_cd: false,
            });
        let actions = self.menu_actions(&targets, cx);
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
            REVEAL_ACTION => self.reveal_menu_entry(cx),
            CD_ACTION => self.cd_menu_entry(window, cx),
            DOWNLOAD_ACTION => {
                self.open_download_picker(window, cx);
            }
            COMPRESS_ACTION => self.open_compress_dialog_for_targets(window, cx),
            EXTRACT_ACTION => self.open_extract_dialog_for_entry(window, cx),
            EDIT_ACTION => self.open_remote_file_edit(window, cx),
            OPEN_EDITOR_ACTION => self.open_menu_entry_in_editor(window, cx),
            OPEN_DEFAULT_ACTION => self.open_external_for_entry(window, cx),
            OPEN_WITH_ACTION => self.open_with_for_entry(window, cx),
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

    /// The rows the menu offers, in the WebView's order.
    ///
    /// A row is left out rather than disabled when the entry makes it
    /// meaningless: only a search result can be shown in its folder, only a
    /// folder can be opened in a terminal, and only one archive can be
    /// unpacked at a time.
    fn menu_actions(&self, targets: &MenuTargets, cx: &App) -> Vec<MenuAction> {
        let one_file = targets.one_file();
        let mut actions = vec![row(
            self.text(cx, keys::sftp::COPY_PATH),
            COPY_PATH_ACTION,
            false,
        )];
        if targets.can_reveal {
            actions.push(row(
                self.text(cx, keys::sftp::SHOW_IN_FOLDER),
                REVEAL_ACTION,
                false,
            ));
        }
        if targets.is_dir && targets.can_cd {
            actions.push(row(
                self.text(cx, keys::sftp::OPEN_IN_TERMINAL),
                CD_ACTION,
                false,
            ));
        }
        let download_key = match (targets.count, targets.is_dir) {
            (0, _) => keys::sftp::DOWNLOAD,
            (1, true) => keys::sftp::DOWNLOAD_FOLDER,
            (1, false) => keys::sftp::DOWNLOAD,
            _ => keys::sftp::DOWNLOAD_SELECTED,
        };
        actions.push(row(
            self.text(cx, download_key),
            DOWNLOAD_ACTION,
            targets.count == 0,
        ));
        actions.push(row(
            self.text(cx, keys::sftp::COMPRESS),
            COMPRESS_ACTION,
            targets.count == 0,
        ));
        if targets.count == 1 && targets.can_extract {
            actions.push(row(
                self.text(cx, keys::sftp::EXTRACT),
                EXTRACT_ACTION,
                false,
            ));
        }
        actions.push(row(self.text(cx, keys::sftp::EDIT), EDIT_ACTION, !one_file));
        actions.push(row(
            self.open_editor_label(cx),
            OPEN_EDITOR_ACTION,
            !one_file,
        ));
        actions.push(row(
            self.text(cx, keys::sftp::OPEN_WITH_DEFAULT),
            OPEN_DEFAULT_ACTION,
            !one_file,
        ));
        actions.push(row(
            self.text(cx, keys::sftp::OPEN_WITH),
            OPEN_WITH_ACTION,
            !one_file,
        ));
        actions.push(row(
            self.text(cx, keys::sftp::RENAME),
            RENAME_ACTION,
            targets.count != 1,
        ));
        actions.push(row(
            self.text(cx, keys::sftp::PERMISSIONS),
            PERMISSIONS_ACTION,
            targets.count == 0,
        ));
        actions.push(MenuAction {
            label: "".into(),
            action: "".into(),
            icon: None,
            separator: true,
            disabled: false,
            shortcut: None,
        });
        actions.push(row(
            self.text(cx, keys::sftp::DELETE),
            DELETE_ACTION,
            targets.deleting,
        ));
        actions
    }

    /// The label of the row that hands a file to another program: the
    /// configured editor's name when there is one.
    fn open_editor_label(&self, cx: &App) -> String {
        let editor = self.external_editor.trim();
        if editor.is_empty() {
            return self.text(cx, keys::sftp::OPEN_IN_EDITOR);
        }
        let name = editor_display_name(editor);
        self.text_with(
            cx,
            keys::sftp::OPEN_IN_PROGRAM,
            None,
            &[("program", ArgumentValue::Text(&name))],
        )
    }

    /// The entry path the open menu names, while the controller still holds it.
    fn menu_entry_path(&self) -> Option<String> {
        let tab_id = self.active_tab_id.as_deref()?;
        self.controller
            .with_state(tab_id, |state| {
                state
                    .context_menu
                    .as_ref()
                    .map(|menu| menu.entry_path.clone())
            })
            .flatten()
    }

    /// The one entry the menu acts on, copied for an action that needs it.
    fn menu_target_entry(&self) -> Option<SftpDirectoryEntry> {
        let tab_id = self.active_tab_id.as_deref()?;
        match self
            .controller
            .with_state(tab_id, |state| state.target_entries())?
            .as_slice()
        {
            [entry] => Some(entry.clone()),
            _ => None,
        }
    }

    /// Closes the search and opens the folder holding the menu's match, with
    /// that match highlighted once the listing arrives.
    fn reveal_menu_entry(&mut self, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(path) = self.menu_entry_path() else {
            return;
        };
        if self.controller.reveal_entry(&tab_id, connection, &path) {
            cx.notify();
        }
    }

    /// Writes `cd` for the menu's folder into the terminal.
    fn cd_menu_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.menu_entry_path() else {
            return;
        };
        self.cd_in_terminal(path, window, cx);
    }

    /// Opens the menu's one target file in the configured editor.
    ///
    /// Without a configured editor the file opens in its default program,
    /// since the row promises to hand it to another program either way.
    fn open_menu_entry_in_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.external_editor.trim().to_owned();
        if editor.is_empty() {
            self.open_external_for_entry(window, cx);
            return;
        }
        let Some((tab_id, connection)) = self.active_target() else {
            return;
        };
        let Some(entry) = self.menu_target_entry() else {
            return;
        };
        let open_in = OpenIn::Program { program: editor };
        self.controller
            .open_external(&tab_id, connection, entry, open_in, false);
        if let Some(snapshot) = self.snapshot() {
            dialogs::sync_input(self, &snapshot, window, cx);
        }
        cx.notify();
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
        self.flush_toasts(cx);
        cx.notify();
    }
}

/// One text row: its label, the action it runs, the icon that action draws
/// and whether it is dimmed.
fn row(label: String, action: &str, disabled: bool) -> MenuAction {
    MenuAction {
        label: label.into(),
        action: action.into(),
        icon: menu_icon(action),
        separator: false,
        disabled,
        shortcut: None,
    }
}

/// The icon a menu row draws for `action`.
///
/// The WebView's menu gives every row a Lucide icon. `MenuIcon` carries the
/// closest subset of those, so each SFTP action names the one that reads most
/// like its label: a copy for the path, a download mark for a transfer, an
/// edit mark for the rows that change a file.
pub(super) fn menu_icon(action: &str) -> Option<MenuIcon> {
    match action {
        COPY_PATH_ACTION => Some(MenuIcon::Copy),
        REVEAL_ACTION => Some(MenuIcon::Search),
        CD_ACTION => Some(MenuIcon::Reopen),
        DOWNLOAD_ACTION => Some(MenuIcon::FileDown),
        COMPRESS_ACTION => Some(MenuIcon::Duplicate),
        EXTRACT_ACTION => Some(MenuIcon::MoveOut),
        EDIT_ACTION => Some(MenuIcon::Edit),
        OPEN_EDITOR_ACTION => Some(MenuIcon::Edit),
        OPEN_DEFAULT_ACTION => Some(MenuIcon::Link),
        OPEN_WITH_ACTION => Some(MenuIcon::Search),
        RENAME_ACTION => Some(MenuIcon::Edit),
        PERMISSIONS_ACTION => Some(MenuIcon::Edit),
        DELETE_ACTION => Some(MenuIcon::Close),
        _ => None,
    }
}
