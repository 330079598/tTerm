//! The SFTP drawer: a view that follows the window's active tab.
//!
//! The controller keeps every tab's directory, history and in-flight
//! requests. This view only reads the active tab's state and forwards the
//! user's actions to it, so switching tabs changes what is on screen without
//! touching either session. The actions live in [`super::actions`], the bands
//! of the panel in their own modules, and the context menu and the dialogs in
//! [`super::context_menu`] and [`super::dialogs`].
//!
//! The drawer is a sheet over the terminal rather than a docked sidebar: the
//! window mounts it in a box that spans the pane's full width and starts just
//! below the strip of terminal at the top, as `.sftp-drawer` does in the WebView.
//! It therefore fills that box and has no width of its own to drag.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Entity, ExternalPaths, FocusHandle, MouseMoveEvent, Pixels,
    Subscription, UniformListScrollHandle, Window, div, px,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::delete::DeleteProgressEvent;
use tterm_core::events::sftp::external::ExternalEdit;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::view::paths::SftpBreadcrumb;
use tterm_core::sftp::view::sort::SftpViewPreferences;
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::column_widths::{ColumnResizeDrag, SftpColumnWidths};
use super::context_menu::SftpEntryMenu;
use super::controller::transfer_retry::TransferObserver;
use super::controller::{SftpDrawerController, SftpWake};
use super::dialog_state::{SftpContextMenuState, SftpDialogState};
use super::dialogs::{self, DialogInput};
use super::drag_out::DragOutPressState;
use super::notices;
use super::search_state::SftpSearchState;
use super::side_buttons::SideButtonPressState;
use crate::locale::Locale;

#[path = "pointer_selection.rs"]
mod pointer_selection;

use self::pointer_selection::PointerSweep;

#[cfg(test)]
#[path = "context_menu_tests.rs"]
mod context_menu_tests;
#[cfg(test)]
#[path = "pointer_selection_tests.rs"]
mod pointer_selection_tests;
#[cfg(test)]
#[path = "row_tests.rs"]
mod row_tests;

/// The drawer root the window mounts inside the active pane's overlay.
pub const DRAWER_ID: &str = "sftp-drawer";
/// One table row's height; the virtualized list measures every row with it.
/// It matches the `min-height: 30px` every `.sftp-row` has in the WebView.
pub const ROW_HEIGHT: f32 = 30.0;
/// The fixed header above the table.
pub const HEADER_HEIGHT: f32 = 38.0;
/// The sortable column titles above the rows.
pub const TABLE_HEADER_HEIGHT: f32 = 26.0;

/// Runs when the drawer's own close button is pressed. The window restores
/// the terminal pane's focus, which the drawer cannot reach itself.
pub type CloseHook = Rc<dyn Fn(&mut Window, &mut App)>;

/// Shows one report in the window's toast stack, which owns the timer.
pub type ToastHook = Rc<dyn Fn(ToastVariant, String, Option<String>, &mut App)>;

/// Writes one directory into the active tab's terminal.
///
/// The drawer composes the line and the hook owns the session: it refuses
/// while a command holds the shell, writes `cd` into the prompt otherwise and
/// returns why it could not. The drawer closes itself once the hook succeeds,
/// so the hook never updates the drawer it is called from.
pub type CdHook = Rc<dyn Fn(&str, &mut Window, &mut App) -> Result<(), String>>;

/// One file the drawer asks the workspace to open in an editor tab.
#[derive(Clone, Debug)]
pub struct OpenRemoteFileRequest {
    /// The session whose connection reads and saves the file.
    pub source_tab_id: String,
    /// The source connection as the drawer acts on it, root through sudo
    /// included.
    pub connection: PtyConnectionOptions,
    /// The file to edit.
    pub entry: SftpDirectoryEntry,
}

/// Opens a remote file in a workspace editor tab, or focuses the tab that
/// already shows it. The answer says whether the workspace took the request;
/// a drawer without a window behind it leaves the file to its own dialog.
pub type OpenRemoteFileHook = Rc<dyn Fn(OpenRemoteFileRequest, &mut Window, &mut App) -> bool>;

/// Everything the drawer's subviews read from the active tab's drawer.
#[derive(Debug, Clone)]
pub(super) struct DrawerSnapshot {
    pub(super) tab_id: String,
    pub(super) open: bool,
    pub(super) loading: bool,
    pub(super) error: Option<String>,
    pub(super) current_path: String,
    pub(super) raw_count: usize,
    pub(super) visible_count: usize,
    pub(super) preferences: SftpViewPreferences,
    pub(super) can_go_back: bool,
    pub(super) can_go_forward: bool,
    pub(super) can_go_up: bool,
    pub(super) path_editing: bool,
    pub(super) selected_paths: Vec<String>,
    pub(super) active_path: Option<String>,
    pub(super) is_deleting: bool,
    pub(super) delete_progress: Option<DeleteProgressEvent>,
    pub(super) dialog: SftpDialogState,
    pub(super) context_menu: Option<SftpContextMenuState>,
    pub(super) breadcrumbs: Vec<SftpBreadcrumb>,
    /// Whether a row click toggles selection instead of replacing it.
    pub(super) selection_mode: bool,
    /// Whether a conflict pre-flight check is in flight.
    pub(super) checking_conflicts: bool,
    /// Whether the drawer has ever listed a directory.
    pub(super) has_listing: bool,
    /// Whether the drawer works on the host as root, through sudo.
    pub(super) sudo_mode: bool,
    /// The folder the last failed request tried to open, which opening as
    /// root reopens instead of the folder on screen.
    pub(super) failed_path: Option<String>,
    /// Whether the drawer follows the directory the terminal's shell reports.
    pub(super) follows_terminal: bool,
    /// The directory the terminal's shell last reported, when it reports one.
    pub(super) terminal_cwd: Option<String>,
    /// The header's search field, its filter and the search of subfolders.
    pub(super) search: SftpSearchState,
    /// The files the user keeps open in other programs.
    pub(super) external_edits: Vec<ExternalEdit>,
    /// Whether the files button shows its menu of open copies.
    pub(super) external_menu_open: bool,
    /// The file table's column weights, which its header and rows share.
    pub(super) column_widths: SftpColumnWidths,
}

impl DrawerSnapshot {
    /// How many rows are selected.
    pub(super) fn selection_count(&self) -> usize {
        self.selected_paths.len()
    }

    /// Whether a modal dialog is open.
    pub(super) fn dialog_open(&self) -> bool {
        !self.dialog.is_none()
    }
}

/// One window's SFTP drawer, a sheet over the active pane's terminal.
pub struct SftpDrawerView {
    pub(super) controller: Arc<SftpDrawerController>,
    pub(super) locale: Entity<Locale>,
    pub(super) theme: Theme,
    /// Whether the window blurs behind it, which makes the drawer ground clear.
    pub(super) window_blur: bool,
    /// The saved content opacity, used by the header card over the blur.
    pub(super) window_opacity_percent: u8,
    /// The tab whose drawer is on screen.
    pub(super) active_tab_id: Option<String>,
    /// The connection options that tab was opened with; only the backend
    /// reads them, and they stay out of the workspace.
    pub(super) active_connection: Option<PtyConnectionOptions>,
    /// The path field, while the bar is editing.
    pub(super) path_input: Option<Entity<InputState>>,
    pub(super) path_subscription: Option<Subscription>,
    /// The search field, while the header's search box is open.
    pub(super) search_input: Option<Entity<InputState>>,
    pub(super) search_subscription: Option<Subscription>,
    /// The directory the active terminal's shell last reported.
    pub(super) terminal_cwd: Option<String>,
    /// The text field of the dialog on screen, while it has one.
    pub(super) dialog_input: Option<DialogInput>,
    /// Bounds the open dialog's tab cycle and receives Escape and Enter.
    pub(super) dialog_focus: FocusHandle,
    /// The row menu, which the window draws above the drawer.
    pub(super) menu: SftpEntryMenu,
    pub(super) list_scroll: UniformListScrollHandle,
    /// The list's viewport, measured on every paint so a pointer sweep can
    /// turn a window position into a row index.
    pub(super) list_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The press a drag is sweeping rows from, until the button comes up.
    pub(super) pointer_sweep: Option<PointerSweep>,
    /// Set once a sweep moved, so the click that ends it does nothing.
    pub(super) pointer_moved: bool,
    /// The press that may become a drag out of the list, and the click that a
    /// started drag must swallow.
    pub(super) drag_out: DragOutPressState,
    /// The side-button press waiting for its release inside the drawer.
    pub(super) side_button_press: SideButtonPressState,
    /// The column divider a press is dragging, until the pointer comes up.
    pub(super) column_resize: Option<ColumnResizeDrag>,
    /// The table's width, measured on every paint so a divider drag can turn
    /// pixels into column weights.
    pub(super) table_room: Rc<Cell<f32>>,
    /// Whether local paths are being dragged over the table.
    pub(super) drag_over: bool,
    /// The program the settings name as the external editor, empty until one
    /// is configured.
    pub(super) external_editor: String,
    /// The animation the drawer's loading spinners draw, taken from the agent
    /// indicator settings.
    pub(super) working_style: WorkingStyle,
    pub(super) focus: FocusHandle,
    /// The directory a single-file download's save dialog starts in; `None`
    /// when the drawer has no services behind it, as in a test.
    pub(super) download_dir: Option<PathBuf>,
    close_hook: Option<CloseHook>,
    /// Writes a folder into the active tab's terminal; `None` in a test
    /// or a preview without a window behind the drawer.
    pub(super) cd_hook: Option<CdHook>,
    /// Opens a file in a workspace editor tab; `None` in a preview without a
    /// window behind the drawer.
    open_remote_file_hook: Option<OpenRemoteFileHook>,
    /// Shows a report in the window's toast stack; `None` in a preview
    /// without a window behind the drawer.
    toast_hook: Option<ToastHook>,
}

impl SftpDrawerView {
    /// Builds the drawer for a running window and starts listening for the
    /// controller's completion wake-ups.
    pub fn live(
        locale: Entity<Locale>,
        theme: Theme,
        services: Arc<AppServices>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (wake, receiver) = wake_channel();
        let download_dir = services
            .shared
            .paths
            .download_dir
            .clone()
            .unwrap_or_else(|| services.shared.paths.data_dir.clone());
        let controller = Arc::new(SftpDrawerController::live(
            Arc::clone(&services),
            Arc::clone(&wake),
        ));
        let mut view = Self::create(controller, locale, theme, receiver, cx);
        view.download_dir = Some(download_dir);
        view
    }

    /// The controller the window and its tests read a tab's state from.
    pub(crate) fn controller(&self) -> Arc<SftpDrawerController> {
        Arc::clone(&self.controller)
    }

    /// Records the observer the window's transfer manager listens on.
    pub(crate) fn set_transfer_observer(&self, observer: TransferObserver) {
        self.controller.set_transfer_observer(observer);
    }

    fn create(
        controller: Arc<SftpDrawerController>,
        locale: Entity<Locale>,
        theme: Theme,
        receiver: UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        let dialog_focus = cx.focus_handle();
        let view = Self {
            controller,
            locale,
            theme,
            window_blur: false,
            window_opacity_percent: 100,
            active_tab_id: None,
            active_connection: None,
            path_input: None,
            path_subscription: None,
            search_input: None,
            search_subscription: None,
            terminal_cwd: None,
            dialog_input: None,
            dialog_focus,
            menu: SftpEntryMenu::new(theme),
            list_scroll: UniformListScrollHandle::new(),
            list_bounds: Rc::new(Cell::new(None)),
            pointer_sweep: None,
            pointer_moved: false,
            drag_out: DragOutPressState::default(),
            side_button_press: SideButtonPressState::default(),
            column_resize: None,
            table_room: Rc::new(Cell::new(0.0)),
            drag_over: false,
            external_editor: String::new(),
            working_style: WorkingStyle::Ring,
            focus: cx.focus_handle(),
            download_dir: None,
            close_hook: None,
            cd_hook: None,
            open_remote_file_hook: None,
            toast_hook: None,
        };
        // The controller runs its loads on the core runtime; this task brings
        // each finished request back to the UI thread so the list repaints and
        // the reports it queued reach the window's toast stack.
        cx.spawn(async move |this, cx| {
            let mut receiver = receiver;
            while receiver.recv().await.is_some() {
                if this
                    .update(cx, |view, cx| {
                        view.flush_toasts(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        view
    }

    /// Points the drawer at the active tab, or at no tab when it is not SSH.
    ///
    /// The window calls this on every render, so a tab switch made anywhere
    /// shows the right drawer without each switch site knowing about SFTP.
    pub fn sync_tab(
        &mut self,
        tab: Option<(String, PtyConnectionOptions)>,
        cx: &mut Context<Self>,
    ) {
        let tab_id = tab.as_ref().map(|(id, _)| id.clone());
        if tab_id != self.active_tab_id {
            // A press belongs to one tab's listing, so switching tabs drops it
            // and the click suppression it may still carry.
            self.drag_out.cancel();
            self.side_button_press.cancel();
            self.discard_path_input();
            self.discard_search_input();
            self.terminal_cwd = None;
            if let Some(previous) = self.active_tab_id.clone() {
                self.controller.set_path_editing(&previous, false);
                self.controller.close_context_menu(&previous);
                self.controller.close_external_edits_menu(&previous);
                self.controller.close_dialog(&previous);
            }
            self.active_tab_id = tab_id;
            self.active_connection = tab.map(|(_, connection)| connection);
            cx.notify();
            return;
        }
        if let Some((_, connection)) = tab {
            self.active_connection = Some(connection);
        }
    }

    /// Records the window's close behavior for the drawer's close button.
    pub fn set_close_hook(&mut self, hook: CloseHook) {
        self.close_hook = Some(hook);
    }

    /// Records how a folder is written into the active tab's terminal.
    pub fn set_cd_hook(&mut self, hook: CdHook) {
        self.cd_hook = Some(hook);
    }

    /// Records where a report about a finished action is shown.
    pub fn set_toast_hook(&mut self, hook: ToastHook) {
        self.toast_hook = Some(hook);
    }

    /// Drains every tab's queued reports into the window's toast stack.
    ///
    /// Deletions use localized wording; other reports use their own message.
    pub(super) fn flush_toasts(&self, cx: &mut App) {
        let notices = self.controller.take_pending_notices();
        let Some(hook) = self.toast_hook.as_ref() else {
            return;
        };
        for notice in notices {
            let (variant, title, description) =
                notices::format_notice_toast(self.locale.read(cx), notice);
            hook(variant, title, description, cx);
        }
    }

    /// Records where a file is opened as a workspace editor tab.
    pub fn set_open_remote_file_hook(&mut self, hook: OpenRemoteFileHook) {
        self.open_remote_file_hook = Some(hook);
    }

    /// Asks the window to open `request` in a workspace editor tab.
    ///
    /// Returns whether the window took it, which a preview without one never
    /// does.
    pub(super) fn request_remote_editor(
        &self,
        request: OpenRemoteFileRequest,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.open_remote_file_hook
            .as_ref()
            .is_some_and(|hook| hook(request, window, cx))
    }

    /// Whether the drawer can change the terminal's directory, which needs the
    /// window's hook.
    pub(super) fn can_cd(&self) -> bool {
        self.cd_hook.is_some()
    }

    /// Records the program the settings name as the external editor.
    ///
    /// The window forwards it on every render, so the value is compared first
    /// and only a change repaints.
    pub fn set_external_editor(&mut self, program: &str, cx: &mut Context<Self>) {
        if self.external_editor == program {
            return;
        }
        self.external_editor = program.to_owned();
        cx.notify();
    }

    /// Sets the animation the drawer's loading spinners draw, taken from the
    /// agent indicator settings.
    pub fn set_working_style(&mut self, style: WorkingStyle, cx: &mut Context<Self>) {
        if self.working_style == style {
            return;
        }
        self.working_style = style;
        cx.notify();
    }

    /// Records the directory the active terminal's shell reports and lets
    /// following move the drawer there.
    ///
    /// The window forwards the report on every render, so the value is stored
    /// first and only a change repaints; the controller decides whether the
    /// drawer should actually follow it.
    pub fn sync_terminal_cwd(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        let changed = self.terminal_cwd != cwd;
        self.terminal_cwd = cwd;
        if let Some((tab_id, connection)) = self.active_target() {
            self.controller
                .sync_terminal_cwd(&tab_id, connection, self.terminal_cwd.as_deref());
        }
        if changed {
            cx.notify();
        }
    }

    /// Opens or closes the active tab's drawer and returns whether it is open.
    pub fn toggle(
        &mut self,
        tab_id: String,
        connection: PtyConnectionOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_tab(Some((tab_id.clone(), connection.clone())), cx);
        let open = self.controller.toggle(&tab_id, connection);
        if open {
            self.focus.focus(window, cx);
        } else {
            self.clear_overlays(&tab_id, window, cx);
        }
        cx.notify();
        open
    }

    /// Closes the active drawer and lets the window return the keyboard to
    /// the pane. The drawer closes itself first: the hook must not update the
    /// drawer this listener is already updating.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A press left over from a drag that ended outside the window must
        // not act on a drawer that is gone.
        self.drag_out.cancel();
        self.side_button_press.cancel();
        if let Some((tab_id, connection)) = self.active_target()
            && self.controller.is_open(&tab_id)
        {
            self.controller.toggle(&tab_id, connection);
            self.clear_overlays(&tab_id, window, cx);
            cx.notify();
        }
        if let Some(hook) = self.close_hook.clone() {
            hook(window, cx);
        }
    }

    /// Forgets a closed tab's drawer. The window calls this before dropping
    /// the tab's binding, which is what releases the pooled channels.
    pub fn remove_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        self.controller.remove_tab(tab_id);
        if self.active_tab_id.as_deref() == Some(tab_id) {
            self.drag_out.cancel();
            self.side_button_press.cancel();
            self.active_tab_id = None;
            self.active_connection = None;
            self.discard_path_input();
            cx.notify();
        }
    }

    /// Repaints with a new palette without touching any drawer state.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        self.menu.set_theme(theme, cx);
        cx.notify();
    }

    /// Whether the active tab's drawer is on screen.
    pub fn is_open(&self) -> bool {
        self.active_tab_id
            .as_deref()
            .is_some_and(|tab_id| self.controller.is_open(tab_id))
    }

    /// Whether the drawer, rather than a pane, owns the keyboard.
    pub fn has_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Whether the path bar is showing its text field.
    pub fn is_editing_path(&self) -> bool {
        self.active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| state.path_editing)
            })
            .unwrap_or(false)
    }

    /// The active tab's drawer, copied for one render pass.
    pub(super) fn snapshot(&self) -> Option<DrawerSnapshot> {
        let tab_id = self.active_tab_id.clone()?;
        self.controller.with_state(&tab_id, |state| DrawerSnapshot {
            tab_id: tab_id.clone(),
            open: state.open,
            loading: state.loading,
            error: state.error.clone(),
            current_path: state.current_path.clone(),
            raw_count: state.raw_entries.len(),
            visible_count: state.visible_entries.len(),
            preferences: state.preferences,
            can_go_back: state.can_go_back(),
            can_go_forward: state.can_go_forward(),
            can_go_up: state.can_go_up(),
            path_editing: state.path_editing,
            selected_paths: state.selection.selected_paths.clone(),
            active_path: state.selection.active_path.clone(),
            is_deleting: state.is_deleting,
            delete_progress: state.delete_progress.clone(),
            dialog: state.dialog.clone(),
            context_menu: state.context_menu.clone(),
            breadcrumbs: state.breadcrumbs(),
            selection_mode: state.selection_mode,
            checking_conflicts: state.checking_conflicts,
            has_listing: state.history.index >= 0,
            sudo_mode: state.sudo_mode,
            failed_path: state.failed_path.clone(),
            follows_terminal: state.follows_terminal,
            terminal_cwd: self.terminal_cwd.clone(),
            search: state.search.clone(),
            external_edits: state.external.edits.clone(),
            external_menu_open: state.external.menu_open,
            column_widths: state.column_widths,
        })
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an SFTP drawer label: {error}");
            key.as_str().to_string()
        })
    }

    /// Translates one label with interpolation arguments and an optional
    /// plural count.
    pub(super) fn text_with(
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
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an SFTP drawer label: {error}");
                key.as_str().to_string()
            })
    }

    /// The window-level layer holding the open dialog, the row menu or the
    /// menu of files open in other programs.
    ///
    /// The window calls this at its root, so a modal covers the full window
    /// and a menu opened near the drawer's edge is not clipped by it. It also
    /// closes an overlay whose controller state went away, which is what a tab
    /// switch or a closed drawer leaves behind.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snapshot = self.snapshot();
        let open = snapshot.as_ref().is_some_and(|snapshot| snapshot.open);
        let Some(snapshot) = snapshot.filter(|_| open) else {
            self.clear_overlays_for_state(window, cx);
            return None;
        };
        dialogs::sync_input(self, &snapshot, window, cx);
        if snapshot.context_menu.is_none() && self.menu.is_open(cx) {
            self.menu.dismiss(window, cx);
        }
        if let Some(dialog) = dialogs::overlay(self, &snapshot, cx) {
            return Some(dialog);
        }
        if let Some(menu) = self.menu.render() {
            return Some(menu);
        }
        self.external_edits_menu(&snapshot, cx)
    }

    /// Dismisses the open dialog or menu, as Escape does. Returns whether
    /// there was one, so the window keeps the key away from the pane.
    pub fn dismiss_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return false;
        };
        let dialog = self
            .controller
            .with_state(&tab_id, |state| state.dialog.clone())
            .unwrap_or_default();
        if !dialog.is_none() {
            if !dialog.is_busy() {
                self.cancel_dialog(window, cx);
            }
            return true;
        }
        // The files menu is a popover rather than a modal, so it closes before
        // the row menu behind it.
        if self.external_menu_open() {
            self.close_external_edits_menu(cx);
            return true;
        }
        if self.menu.is_open(cx) || self.context_menu_open() {
            self.menu.dismiss(window, cx);
            self.controller.close_context_menu(&tab_id);
            cx.notify();
            return true;
        }
        false
    }

    /// Whether the files button shows its menu of open copies.
    pub(super) fn external_menu_open(&self) -> bool {
        self.active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| state.external.menu_open)
            })
            .unwrap_or(false)
    }

    /// Whether the active tab's controller still names a context menu.
    pub(super) fn context_menu_open(&self) -> bool {
        self.active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| state.context_menu.is_some())
            })
            .unwrap_or(false)
    }

    /// Drops the dialog and the menus a tab no longer shows.
    fn clear_overlays(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.close_dialog(tab_id);
        self.controller.close_context_menu(tab_id);
        self.controller.close_external_edits_menu(tab_id);
        self.menu.dismiss(window, cx);
        dialogs::drop_input(self, window, cx);
        self.drop_search_input(window, cx);
    }

    /// Drops the overlays whose tab is no longer the one on screen.
    fn clear_overlays_for_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.dismiss(window, cx);
        dialogs::drop_input(self, window, cx);
        self.drop_search_input(window, cx);
    }

    pub(super) fn active_target(&self) -> Option<(String, PtyConnectionOptions)> {
        Some((self.active_tab_id.clone()?, self.active_connection.clone()?))
    }

    pub(super) fn discard_path_input(&mut self) {
        self.path_input = None;
        self.path_subscription = None;
    }

    /// Forgets the search field without moving the keyboard, as a tab switch
    /// leaves it.
    pub(super) fn discard_search_input(&mut self) {
        self.search_input = None;
        self.search_subscription = None;
    }
}

impl Render for SftpDrawerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snapshot) = self.snapshot() else {
            return div().into_any_element();
        };
        if !snapshot.open {
            return div().into_any_element();
        }
        if !snapshot.path_editing {
            self.discard_path_input();
        }
        if self.drag_over && !cx.has_active_drag() {
            self.drag_over = false;
        }
        self.sync_search_input(&snapshot, window, cx);
        let colors = self.theme.colors;
        let root = div()
            .id(DRAWER_ID)
            .debug_selector(|| DRAWER_ID.to_string())
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .when(!self.window_blur, |root| {
                root.bg(hsla(colors.background, 1.0))
            })
            .text_color(hsla(colors.foreground, 1.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::list_key))
            .on_drag_move::<ExternalPaths>(cx.listener(|this, event, _, cx| {
                // The listener hears every move of a local file drag in the
                // window, so the hint only shows while the pointer is over
                // the drawer's own bounds.
                this.handle_external_drag_move(event, cx);
            }))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths, _window, cx| {
                // A file or folder dropped anywhere on the drawer lands in the
                // directory on screen, like the WebView's drop target.
                this.handle_external_drop(paths, cx);
            }))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                // A drag released outside the drawer never reports a drop, so
                // the next plain move takes the hint down again.
                if this.drag_over && !cx.has_active_drag() {
                    this.drag_over = false;
                    cx.notify();
                }
            }));
        self.attach_side_button_handlers(root, cx)
            .child(self.header(&snapshot, window, cx))
            .child(self.error_alert(&snapshot, cx))
            .child(self.search_status(&snapshot, cx))
            .child(self.table(&snapshot, cx))
            .into_any_element()
    }
}

fn wake_channel() -> (SftpWake, UnboundedReceiver<()>) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let wake: SftpWake = Arc::new(move || {
        let _ = sender.send(());
    });
    (wake, receiver)
}
