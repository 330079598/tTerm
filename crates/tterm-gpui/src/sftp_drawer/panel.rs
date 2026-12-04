//! The docked SFTP drawer: a view that follows the window's active tab.
//!
//! The controller keeps every tab's directory, history and in-flight
//! requests. This view only reads the active tab's state and forwards the
//! user's actions to it, so switching tabs changes what is on screen without
//! touching either session. The actions live in [`super::actions`], the drag
//! in [`super::resize`], and the three bands of the panel in their own
//! modules.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, Subscription, UniformListScrollHandle, Window, div, px,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::sftp::view::paths::SftpBreadcrumb;
use tterm_core::sftp::view::sort::SftpViewPreferences;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::controller::{SftpDrawerController, SftpWake};
use super::resize::ResizeDrag;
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
    pub(super) raw_count: usize,
    pub(super) visible_count: usize,
    pub(super) preferences: SftpViewPreferences,
    pub(super) can_go_back: bool,
    pub(super) can_go_forward: bool,
    pub(super) can_go_up: bool,
    pub(super) path_editing: bool,
    pub(super) selected_path: Option<String>,
    pub(super) breadcrumbs: Vec<SftpBreadcrumb>,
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
    pub(super) list_scroll: UniformListScrollHandle,
    pub(super) focus: FocusHandle,
    pub(super) resizing: Option<ResizeDrag>,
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
        let controller = Arc::new(SftpDrawerController::live(
            Arc::clone(&services),
            Arc::clone(&wake),
        ));
        Self::create(controller, locale, theme, receiver, cx)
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
        let view = Self {
            controller,
            locale,
            theme,
            active_tab_id: None,
            active_connection: None,
            path_input: None,
            path_subscription: None,
            list_scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            resizing: None,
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
            self.discard_path_input();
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
            self.discard_path_input();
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
            raw_count: state.raw_entries.len(),
            visible_count: state.visible_entries.len(),
            preferences: state.preferences,
            can_go_back: state.can_go_back(),
            can_go_forward: state.can_go_forward(),
            can_go_up: state.can_go_up(),
            path_editing: state.path_editing,
            selected_path: state.selected_path().map(str::to_owned),
            breadcrumbs: state.breadcrumbs(),
        })
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an SFTP drawer label: {error}");
            key.as_str().to_string()
        })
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
            .child(self.header(&snapshot, cx))
            .child(self.path_bar(&snapshot, window, cx))
            .child(self.table(&snapshot, cx))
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
