//! The docked SFTP drawer: a view that follows the window's active tab.
//!
//! The controller keeps every tab's directory, history and in-flight
//! requests. This view only reads the active tab's state and forwards the
//! user's actions to it, so switching tabs changes what is on screen without
//! touching either session. The actions live in [`super::actions`], the drag
//! in [`super::resize`], the three bands of the panel in their own modules,
//! and the context menu and the dialogs in [`super::context_menu`] and
//! [`super::dialogs`].

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, Subscription,
    UniformListScrollHandle, Window, div, px,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::delete::DeleteProgressEvent;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_core::sftp::view::paths::SftpBreadcrumb;
use tterm_core::sftp::view::sort::SftpViewPreferences;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::context_menu::SftpEntryMenu;
use super::controller::{SftpDrawerController, SftpWake};
use super::dialog_state::{SftpContextMenuState, SftpDialogState};
use super::dialogs::{self, DialogInput};
use super::resize::ResizeDrag;
use super::state::SftpStatusNotice;
use super::transfer_actions::external_paths;
use super::transfers::SftpTransferItem;
use crate::locale::Locale;

/// The drawer root the window mounts beside the panes.
pub const DRAWER_ID: &str = "sftp-drawer";
/// One table row's height; the virtualized list measures every row with it.
pub const ROW_HEIGHT: f32 = 28.0;
/// The fixed header above the path bar.
pub const HEADER_HEIGHT: f32 = 38.0;
/// The path bar, which swaps between breadcrumbs and a text field.
pub const PATH_BAR_HEIGHT: f32 = 34.0;
/// The sortable column titles above the rows.
pub const TABLE_HEADER_HEIGHT: f32 = 26.0;

/// Runs when the drawer's own close button is pressed. The window restores
/// the terminal pane's focus, which the drawer cannot reach itself.
pub type CloseHook = Rc<dyn Fn(&mut Window, &mut App)>;

/// Everything the drawer's subviews read from the active tab's drawer.
#[derive(Debug, Clone)]
pub(super) struct DrawerSnapshot {
    pub(super) tab_id: String,
    pub(super) open: bool,
    pub(super) width: f32,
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
    /// The uploads and downloads this drawer follows, oldest first.
    pub(super) transfers: Vec<SftpTransferItem>,
    /// Whether a conflict pre-flight check is in flight.
    pub(super) checking_conflicts: bool,
    /// The newest report about a deletion, a copy or a transfer.
    pub(super) status_notice: Option<SftpStatusNotice>,
    /// Whether the drawer has ever listed a directory.
    pub(super) has_listing: bool,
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

    /// Whether the transfer list holds a finished transfer.
    pub(super) fn has_finished_transfers(&self) -> bool {
        self.transfers.iter().any(|item| !item.status.is_active())
    }
}

/// One window's SFTP drawer, docked beside the terminal panes.
pub struct SftpDrawerView {
    pub(super) controller: Arc<SftpDrawerController>,
    pub(super) locale: Entity<Locale>,
    pub(super) theme: Theme,
    /// The tab whose drawer is on screen.
    pub(super) active_tab_id: Option<String>,
    /// The connection options that tab was opened with; only the backend
    /// reads them, and they stay out of the workspace.
    pub(super) active_connection: Option<PtyConnectionOptions>,
    /// The path field, while the bar is editing.
    pub(super) path_input: Option<Entity<InputState>>,
    pub(super) path_subscription: Option<Subscription>,
    /// The text field of the dialog on screen, while it has one.
    pub(super) dialog_input: Option<DialogInput>,
    /// Bounds the open dialog's tab cycle and receives Escape and Enter.
    pub(super) dialog_focus: FocusHandle,
    /// The row menu, which the window draws above the drawer.
    pub(super) menu: SftpEntryMenu,
    pub(super) list_scroll: UniformListScrollHandle,
    pub(super) focus: FocusHandle,
    pub(super) resizing: Option<ResizeDrag>,
    /// The directory a single-file download's save dialog starts in; `None`
    /// when the drawer has no services behind it, as in a test.
    pub(super) download_dir: Option<PathBuf>,
    close_hook: Option<CloseHook>,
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

    /// The controller the window's tests read a tab's state from.
    #[cfg(test)]
    pub(crate) fn controller(&self) -> Arc<SftpDrawerController> {
        Arc::clone(&self.controller)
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
            active_tab_id: None,
            active_connection: None,
            path_input: None,
            path_subscription: None,
            dialog_input: None,
            dialog_focus,
            menu: SftpEntryMenu::new(theme),
            list_scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            resizing: None,
            download_dir: None,
            close_hook: None,
        };
        // The controller runs its loads on the core runtime; this task brings
        // each finished request back to the UI thread so the list repaints.
        cx.spawn(async move |this, cx| {
            let mut receiver = receiver;
            while receiver.recv().await.is_some() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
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
            self.discard_path_input();
            if let Some(previous) = self.active_tab_id.clone() {
                self.controller.set_path_editing(&previous, false);
                self.controller.close_context_menu(&previous);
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
            self.resizing = None;
        }
        cx.notify();
        open
    }

    /// Closes the active drawer and lets the window return the keyboard to
    /// the pane. The drawer closes itself first: the hook must not update the
    /// drawer this listener is already updating.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((tab_id, connection)) = self.active_target()
            && self.controller.is_open(&tab_id)
        {
            self.controller.toggle(&tab_id, connection);
            self.clear_overlays(&tab_id, window, cx);
            self.resizing = None;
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
            width: state.width,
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
            transfers: state.transfers.clone(),
            checking_conflicts: state.checking_conflicts,
            status_notice: state.status_notice.clone(),
            has_listing: state.history.index >= 0,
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

    /// The window-level layer holding the open dialog or the row menu.
    ///
    /// The window calls this at its root, so a modal covers the full window
    /// instead of being clipped to the drawer's width. It also closes an
    /// overlay whose controller state went away, which is what a tab switch or
    /// a closed drawer leaves behind.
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
        self.menu.render()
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
        if self.menu.is_open(cx) || self.context_menu_open() {
            self.menu.dismiss(window, cx);
            self.controller.close_context_menu(&tab_id);
            cx.notify();
            return true;
        }
        false
    }

    /// Whether the active tab's controller still names a context menu.
    fn context_menu_open(&self) -> bool {
        self.active_tab_id
            .as_deref()
            .and_then(|tab_id| {
                self.controller
                    .with_state(tab_id, |state| state.context_menu.is_some())
            })
            .unwrap_or(false)
    }

    /// Drops the dialog and the menu a tab no longer shows.
    fn clear_overlays(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.close_dialog(tab_id);
        self.controller.close_context_menu(tab_id);
        self.menu.dismiss(window, cx);
        dialogs::drop_input(self, window, cx);
    }

    /// Drops the overlays whose tab is no longer the one on screen.
    fn clear_overlays_for_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.dismiss(window, cx);
        dialogs::drop_input(self, window, cx);
    }

    pub(super) fn active_target(&self) -> Option<(String, PtyConnectionOptions)> {
        Some((self.active_tab_id.clone()?, self.active_connection.clone()?))
    }

    pub(super) fn discard_path_input(&mut self) {
        self.path_input = None;
        self.path_subscription = None;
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
        let colors = self.theme.colors;
        let width = snapshot.width;
        div()
            .id(DRAWER_ID)
            .debug_selector(|| DRAWER_ID.to_string())
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h_full()
            .w(px(width))
            .min_w(px(width))
            .bg(hsla(colors.card, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .border_l(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::list_key))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                // A file or folder dropped anywhere on the drawer lands in the
                // directory on screen, like the WebView's drop target.
                this.start_upload_paths(external_paths(paths), cx);
            }))
            .child(self.header(&snapshot, cx))
            .child(self.path_bar(&snapshot, window, cx))
            .child(self.table(&snapshot, cx))
            .child(self.status_notice(&snapshot, cx))
            .child(self.transfer_bar(&snapshot, cx))
            .child(self.resize_handle(cx))
            .child(self.resize_tracker(cx))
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
