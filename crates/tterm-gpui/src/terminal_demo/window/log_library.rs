//! The session log library: the list of logged sessions and their text.
//!
//! The library is one window-level overlay. It reads the same `session_log`
//! services the Tauri commands use, through [`backend::LogLibraryBackend`],
//! and the view never touches the filesystem itself. The selected log's
//! recording is read alongside its text, so the replay view can draw it in a
//! later step; no control here renders those frames yet, and a raw-only
//! session still opens, exports and deletes, and says that it has no text to
//! show.
//!
//! Every entry point is asynchronous: the list, the selected text and every
//! action answer through `cx.spawn`, so a slow log directory never blocks a
//! frame. Tests hand the library an in-memory backend instead.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, Stateful, Task, Window, div,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::icons::FILE;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use self::data::LogEntry;
use self::model::{LoadState, LogConfirm, ReplayLoads, TextState};
use super::Prototype;
use crate::app_window::chrome::actions::action_button;
use crate::locale::Locale;

mod backend;
mod data;
mod list_pane;
mod modal;
mod model;
mod text_pane;

#[cfg(test)]
mod tests;

/// The title-bar entry that opens the library without a session.
pub(super) const BUTTON_ID: &str = "log-library-open";
/// The overlay behind the card.
pub(super) const OVERLAY_ID: &str = "log-library-overlay";
/// The library card itself.
pub(super) const DIALOG_ID: &str = "log-library";
/// The focus trap inside the card.
pub(super) const TRAP_ID: &str = "log-library-trap";
/// The header's Refresh button.
pub(super) const REFRESH_ID: &str = "log-library-refresh";
/// The header's Close button.
pub(super) const CLOSE_ID: &str = "log-library-close";
/// The scrolling list of sessions.
pub(super) const LIST_ID: &str = "log-library-list";
/// The list's loading line.
pub(super) const LIST_LOADING_ID: &str = "log-library-loading";
/// The list's failure and its Retry button.
pub(super) const LIST_ERROR_ID: &str = "log-library-error";
pub(super) const LIST_RETRY_ID: &str = "log-library-retry";
/// The list's empty state.
pub(super) const LIST_EMPTY_ID: &str = "log-library-empty";
/// The note that says why a tab has no log or what an action did.
pub(super) const NOTICE_ID: &str = "log-library-notice";
/// A failed load, delete, export or reveal.
pub(super) const ACTION_ERROR_ID: &str = "log-library-action-error";
/// The selected session's text, or why there is none.
pub(super) const TEXT_ID: &str = "log-library-text";
pub(super) const TEXT_LOADING_ID: &str = "log-library-text-loading";
pub(super) const TEXT_ERROR_ID: &str = "log-library-text-error";
pub(super) const TEXT_RETRY_ID: &str = "log-library-text-retry";
pub(super) const TEXT_MISSING_ID: &str = "log-library-text-missing";
/// The detail header's actions.
pub(super) const EXPORT_ID: &str = "log-library-export";
pub(super) const REVEAL_ID: &str = "log-library-reveal";
pub(super) const DELETE_ID: &str = "log-library-delete";
/// The delete confirmation, its card and its two buttons.
pub(super) const CONFIRM_ID: &str = "log-library-confirm";
pub(super) const CONFIRM_CARD_ID: &str = "log-library-confirm-card";
pub(super) const CONFIRM_ACCEPT_ID: &str = "log-library-confirm-accept";
pub(super) const CONFIRM_CANCEL_ID: &str = "log-library-confirm-cancel";

/// One row's selector, which includes the session id.
pub(super) fn row_id(id: &str) -> String {
    format!("log-library-row-{id}")
}

/// Closes the window-level overlay after the library gives the focus back.
pub(super) type LogCloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// The log library overlay and everything it keeps between frames.
pub(super) struct LogLibrary {
    backend: Arc<dyn backend::LogLibraryBackend>,
    locale: Entity<Locale>,
    theme: Theme,
    close: LogCloseCallback,
    open: bool,
    /// The tab the menu opened on, applied once by the next list answer.
    requested_tab: Option<String>,
    request_pending: bool,
    load_state: LoadState,
    entries: Vec<LogEntry>,
    selected: Option<String>,
    text: TextState,
    /// The selected log's recording, read for the replay view.
    replay: ReplayLoads,
    /// The recording read still expected; dropping it cancels the wait.
    replay_task: Option<Task<()>>,
    replay_tick_task: Option<Task<()>>,
    /// Bumped per list and text read, so an older answer cannot win.
    generation: u64,
    text_generation: u64,
    /// A positive action result, such as where an export went.
    notice: Option<String>,
    /// Why the last load or action failed.
    action_error: Option<String>,
    confirm: Option<LogConfirm>,
    deleting: bool,
    focus: FocusHandle,
    /// Whether the first frame still has to take the keyboard.
    focus_pending: bool,
    /// The focus the window had before the library opened.
    return_focus: Option<FocusHandle>,
}

impl LogLibrary {
    /// Builds the overlay over `backend` and the window's language and theme.
    fn new(
        backend: Arc<dyn backend::LogLibraryBackend>,
        locale: Entity<Locale>,
        theme: Theme,
        close: LogCloseCallback,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            backend,
            locale,
            theme,
            close,
            open: false,
            requested_tab: None,
            request_pending: false,
            load_state: LoadState::Loading,
            entries: Vec::new(),
            selected: None,
            text: TextState::None,
            replay: ReplayLoads::default(),
            replay_task: None,
            replay_tick_task: None,
            generation: 0,
            text_generation: 0,
            notice: None,
            action_error: None,
            confirm: None,
            deleting: false,
            focus: cx.focus_handle(),
            focus_pending: false,
            return_focus: None,
        }
    }

    /// One catalogue label in the window's language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a log library label: {error}");
            key.as_str().to_owned()
        })
    }

    /// One catalogue label with interpolation arguments.
    pub(super) fn text_args(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(arguments))
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a log library template: {error}");
                key.as_str().to_owned()
            })
    }
}

impl Render for LogLibrary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        if self.focus_pending {
            self.focus_pending = false;
            self.return_focus = window.focused(cx);
            let focus = self.focus.clone();
            // Taking the keyboard after the frame keeps the focus change out
            // of the rendering pass that first draws the overlay.
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        let colors = self.theme.colors;
        div()
            .id(OVERLAY_ID)
            .debug_selector(|| OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(colors.background, OVERLAY_OPACITY))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|library, event, window, cx| {
                library.handle_key(event, window, cx);
            }))
            .occlude()
            .child(modal::card(self, window, cx))
            .children(modal::confirm(self, cx))
            .into_any_element()
    }
}

impl Prototype {
    /// Opens the log library, either for one session tab or for every log.
    ///
    /// `tab_id` is the session tab a menu row named. The library selects its
    /// newest log once the list arrives and says so when the tab has none.
    pub(super) fn open_log_library(&mut self, tab_id: Option<String>, cx: &mut Context<Self>) {
        let services = self.factory.sessions.services();
        let backend: Arc<dyn backend::LogLibraryBackend> =
            Arc::new(backend::LiveLogLibraryBackend::new(services));
        let locale = self.ui.locale.clone();
        let theme = self.ui.theme;
        let root = cx.weak_entity();
        let close: LogCloseCallback = Rc::new(move |window, cx| {
            let Some(root) = root.upgrade() else {
                return;
            };
            root.update(cx, |prototype, cx| {
                prototype.close_log_library(window, cx);
            });
        });
        let library = cx.new(|cx| LogLibrary::new(backend, locale, theme, close, cx));
        self.log_library = Some(library.clone());
        library.update(cx, |library, cx| library.open(tab_id, cx));
        cx.notify();
    }

    /// Drops the overlay after the library restored the window's focus.
    fn close_log_library(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.log_library.take().is_some() {
            cx.notify();
        }
    }

    /// The library at the window root, while it is open.
    pub(super) fn log_library_overlay(&self) -> Option<AnyElement> {
        self.log_library
            .as_ref()
            .map(|library| library.clone().into_any_element())
    }

    /// The window's key handler: an open library owns every key.
    ///
    /// Escape closes it and every other key stays out of the workspace, so a
    /// chord or a keystroke cannot reach the shell behind the overlay.
    pub(super) fn workspace_key_with_log_library(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(library) = self.log_library.clone() else {
            self.workspace_key(event, window, cx);
            return;
        };
        library.update(cx, |library, cx| library.handle_key(event, window, cx));
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The title-bar entry that opens the whole library without a session.
    pub(super) fn log_library_button(&self, cx: &mut Context<Self>) -> Stateful<gpui_kit::Div> {
        let label = self
            .ui
            .locale
            .read(cx)
            .text(keys::log_library::TITLE)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the log library title: {error}");
                keys::log_library::TITLE.as_str().to_owned()
            });
        action_button(BUTTON_ID, label, FILE, self.ui.theme).on_click(cx.listener(
            |prototype, _, _, cx| {
                prototype.open_log_library(None, cx);
            },
        ))
    }
}
