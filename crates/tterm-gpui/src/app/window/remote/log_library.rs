//! The session log library: the list of logged sessions, replay and text views.
//!
//! The library is one window-level overlay. It reads the same `session_log`
//! services the Tauri commands use, through [`backend::LogLibraryBackend`],
//! and the view never touches the filesystem itself. Sessions with a raw log
//! open in the interactive replay viewer by default and can switch to plain
//! text when available, while text-only or raw-only sessions fall back cleanly.
//!
//! Every entry point is asynchronous: the list, the selected text, the
//! recording and every action answer through `cx.spawn`, so a slow log
//! directory never blocks a frame. Tests hand the library an in-memory backend
//! instead.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{Escape as InputEscape, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, SharedString, Subscription, Task,
    Window, div,
};
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::components::surface::modal_scrim;
use tterm_ui::tokens::theme::Theme;

use self::data::LogEntry;
use self::model::{LoadState, LogConfirm, LogViewMode, ReplayLoads, TextState};
use crate::app::window::Prototype;
use crate::frontend_state::{self, ReplayViewPreferences};
use crate::locale::Locale;

mod actions;
mod backend;
mod data;
mod list_pane;
mod modal;
mod model;
mod replay_pane;
mod text_pane;
mod text_session;

#[cfg(test)]
mod tests;

/// The overlay behind the card.
pub(in crate::app::window) const OVERLAY_ID: &str = "log-library-overlay";
/// The library card itself.
pub(in crate::app::window) const DIALOG_ID: &str = "log-library";
/// The focus trap inside the card.
pub(in crate::app::window) const TRAP_ID: &str = "log-library-trap";
/// The header's Refresh button.
pub(in crate::app::window) const REFRESH_ID: &str = "log-library-refresh";
/// The header's Close button.
pub(in crate::app::window) const CLOSE_ID: &str = "log-library-close";
/// The scrolling list of sessions and its filter input.
pub(in crate::app::window) const LIST_ID: &str = "log-library-list";
pub(in crate::app::window) const FILTER_ID: &str = "log-library-filter";
/// The filter field's clear button.
pub(in crate::app::window) const FILTER_CLEAR_ID: &str = "log-library-filter-clear";
/// Toggles searching the plain-text content of every session.
pub(in crate::app::window) const FILTER_CONTENT_ID: &str = "log-library-filter-content";
/// The list's batch selection controls.
pub(in crate::app::window) const SELECT_ALL_ID: &str = "log-library-select-all";
pub(in crate::app::window) const DELETE_SELECTED_ID: &str = "log-library-delete-selected";
/// The list's loading line.
pub(in crate::app::window) const LIST_LOADING_ID: &str = "log-library-loading";
/// The list's failure and its Retry button.
pub(in crate::app::window) const LIST_ERROR_ID: &str = "log-library-error";
pub(in crate::app::window) const LIST_RETRY_ID: &str = "log-library-retry";
/// The list's empty and no-match states.
pub(in crate::app::window) const LIST_EMPTY_ID: &str = "log-library-empty";
pub(in crate::app::window) const LIST_NO_MATCH_ID: &str = "log-library-no-match";
/// The list's content-search progress line.
pub(in crate::app::window) const LIST_SEARCHING_ID: &str = "log-library-searching";
/// The note that says why a tab has no log or what an action did.
pub(in crate::app::window) const NOTICE_ID: &str = "log-library-notice";
/// A failed load, delete, export or reveal.
pub(in crate::app::window) const ACTION_ERROR_ID: &str = "log-library-action-error";
/// The detail header's view mode switchers.
pub(in crate::app::window) const VIEW_REPLAY_ID: &str = "log-library-view-replay";
pub(in crate::app::window) const VIEW_TEXT_ID: &str = "log-library-view-text";
/// The replay pane and its controls.
pub(in crate::app::window) const REPLAY_ID: &str = "log-library-replay";
pub(in crate::app::window) const REPLAY_LOADING_ID: &str = "log-library-replay-loading";
pub(in crate::app::window) const REPLAY_ERROR_ID: &str = "log-library-replay-error";
pub(in crate::app::window) const REPLAY_RETRY_ID: &str = "log-library-replay-retry";
pub(in crate::app::window) const REPLAY_PLAY_ID: &str = "log-library-replay-play";
pub(in crate::app::window) const REPLAY_RESTART_ID: &str = "log-library-replay-restart";
pub(in crate::app::window) const REPLAY_END_ID: &str = "log-library-replay-end";
pub(in crate::app::window) const REPLAY_SCRUBBER_ID: &str = "log-library-replay-scrubber";
pub(in crate::app::window) const REPLAY_SLOWER_ID: &str = "log-library-replay-slower";
pub(in crate::app::window) const REPLAY_FASTER_ID: &str = "log-library-replay-faster";
pub(in crate::app::window) const REPLAY_FONT_SMALLER_ID: &str = "log-library-replay-font-smaller";
pub(in crate::app::window) const REPLAY_FONT_LARGER_ID: &str = "log-library-replay-font-larger";
pub(in crate::app::window) const REPLAY_SKIP_IDLE_ID: &str = "log-library-replay-skip-idle";
pub(in crate::app::window) const REPLAY_COPY_ID: &str = "log-library-replay-copy";
pub(in crate::app::window) const REPLAY_FIT_ID: &str = "log-library-replay-fit";
/// The selected session's text, or why there is none.
pub(in crate::app::window) const TEXT_ID: &str = "log-library-text";
pub(in crate::app::window) const TEXT_LOADING_ID: &str = "log-library-text-loading";
pub(in crate::app::window) const TEXT_ERROR_ID: &str = "log-library-text-error";
pub(in crate::app::window) const TEXT_RETRY_ID: &str = "log-library-text-retry";
pub(in crate::app::window) const TEXT_MISSING_ID: &str = "log-library-text-missing";
pub(in crate::app::window) const TEXT_TRUNCATED_ID: &str = "log-library-text-truncated";
/// The detail header's actions.
pub(in crate::app::window) const EXPORT_ID: &str = "log-library-export";
pub(in crate::app::window) const EXPORT_TEXT_ID: &str = "log-library-export-text";
pub(in crate::app::window) const EXPORT_REDACT_ID: &str = "log-library-export-redact";
pub(in crate::app::window) const REVEAL_ID: &str = "log-library-reveal";
pub(in crate::app::window) const DELETE_ID: &str = "log-library-delete";
/// The delete confirmation, its card and its two buttons.
pub(in crate::app::window) const CONFIRM_ID: &str = "log-library-confirm";
pub(in crate::app::window) const CONFIRM_CARD_ID: &str = "log-library-confirm-card";
pub(in crate::app::window) const CONFIRM_ACCEPT_ID: &str = "log-library-confirm-accept";
pub(in crate::app::window) const CONFIRM_CANCEL_ID: &str = "log-library-confirm-cancel";

/// One row's selector, which includes the session id.
pub(in crate::app::window) fn row_id(id: &str) -> String {
    format!("log-library-row-{id}")
}

/// One row's selection checkbox selector, which includes the session id.
pub(in crate::app::window) fn row_check_id(id: &str) -> String {
    format!("log-library-row-check-{id}")
}

/// Closes the window-level overlay after the library gives the focus back.
pub(in crate::app::window) type LogCloseCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// The log library overlay and everything it keeps between frames.
pub(in crate::app::window) struct LogLibrary {
    backend: Arc<dyn backend::LogLibraryBackend>,
    locale: Entity<Locale>,
    theme: Theme,
    palette: TerminalPalette,
    /// The resolved family the replay and plain-text views draw in.
    font_family: SharedString,
    /// The terminal line-height multiplier for the replay rows.
    line_height: f32,
    close: LogCloseCallback,
    open: bool,
    /// The tab the menu opened on, applied once by the next list answer.
    requested_tab: Option<String>,
    request_pending: bool,
    load_state: LoadState,
    entries: Vec<LogEntry>,
    filter_input: Option<Entity<InputState>>,
    filter: String,
    _filter_sub: Option<Subscription>,
    selected: Option<String>,
    view_mode: LogViewMode,
    text: TextState,
    /// The selected log's recording, read for the replay view.
    replay: ReplayLoads,
    /// The replay's font size and fit choice, shared with Tauri.
    replay_view: ReplayViewPreferences,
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
    /// An asciicast or plain-text export is in flight.
    exporting: bool,
    /// Whether asciicast export replaces credentials with `[REDACTED]`.
    redact_export: bool,
    /// Non-recording sessions selected for batch deletion.
    checked: HashSet<String>,
    /// Whether the filter searches log bodies instead of metadata.
    content_search: bool,
    /// Session ids whose content matched the current query.
    content_matches: Option<HashSet<String>>,
    /// A content search is still waiting for its answer.
    content_searching: bool,
    /// Bumped per content search, so an older answer cannot land.
    search_generation: u64,
    search_task: Option<Task<()>>,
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
        palette: TerminalPalette,
        close: LogCloseCallback,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            backend,
            locale,
            theme,
            palette,
            font_family: "monospace".into(),
            line_height: 1.35,
            close,
            open: false,
            requested_tab: None,
            request_pending: false,
            load_state: LoadState::Loading,
            entries: Vec::new(),
            filter_input: None,
            filter: String::new(),
            _filter_sub: None,
            selected: None,
            view_mode: LogViewMode::Replay,
            text: TextState::None,
            replay: ReplayLoads::default(),
            replay_view: frontend_state::load_replay_view(),
            replay_task: None,
            replay_tick_task: None,
            generation: 0,
            text_generation: 0,
            notice: None,
            action_error: None,
            confirm: None,
            deleting: false,
            exporting: false,
            redact_export: false,
            checked: HashSet::new(),
            content_search: false,
            content_matches: None,
            content_searching: false,
            search_generation: 0,
            search_task: None,
            focus: cx.focus_handle(),
            focus_pending: false,
            return_focus: None,
        }
    }

    /// Replaces the restored replay view, for tests that would otherwise
    /// read a default from the process-wide database.
    #[cfg(test)]
    pub(in crate::app::window) fn restore_replay_view_for_test(
        &mut self,
        preferences: ReplayViewPreferences,
    ) {
        self.replay_view = preferences;
    }

    /// Whether the overlay is currently shown.
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    /// Updates the terminal font family and line-height multiplier used by
    /// the replay and plain-text views.
    pub(in crate::app::window) fn set_font(
        &mut self,
        font_family: impl Into<SharedString>,
        line_height: f32,
        cx: &mut Context<Self>,
    ) {
        let font_family = font_family.into();
        let line_height = if line_height.is_finite() {
            line_height.clamp(1.0, 2.5)
        } else {
            1.35
        };
        if self.font_family == font_family && self.line_height == line_height {
            return;
        }
        self.font_family = font_family;
        self.line_height = line_height;
        cx.notify();
    }

    /// Updates the theme and terminal palette while the library is open.
    pub(in crate::app::window) fn set_theme(
        &mut self,
        theme: Theme,
        palette: TerminalPalette,
        cx: &mut Context<Self>,
    ) {
        if self.theme == theme && self.palette == palette {
            return;
        }
        self.theme = theme;
        self.palette = palette;
        cx.notify();
    }

    /// One catalogue label in the window's language.
    pub(in crate::app::window) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a log library label: {error}");
            key.as_str().to_owned()
        })
    }

    /// One catalogue label with interpolation arguments.
    pub(in crate::app::window) fn text_args(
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

    /// One catalogue label with a plural count and interpolation arguments.
    pub(in crate::app::window) fn text_count(
        &self,
        cx: &App,
        key: TranslationKey,
        count: usize,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.locale
            .read(cx)
            .translate(
                TranslationRequest::new(key)
                    .count(count as f64)
                    .arguments(arguments),
            )
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a log library plural label: {error}");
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
            if self.return_focus.is_none() {
                self.return_focus = window.focused(cx);
            }
            let focus = self.focus.clone();
            // Taking the keyboard after the frame keeps the focus change out
            // of the rendering pass that first draws the overlay.
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        div()
            .id(OVERLAY_ID)
            .debug_selector(|| OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_scrim(self.theme))
            .capture_action(cx.listener(|library, _: &InputEscape, window, cx| {
                if library.confirm.is_some() {
                    library.cancel_delete(cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|library, event, window, cx| {
                if library.handle_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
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
    pub(in crate::app::window) fn open_log_library(
        &mut self,
        tab_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let family = self.factory.resolved_font_family(cx);
        let line_height = self.factory.shared_font(cx).line_height;
        if let Some(existing) = self.log_library.clone() {
            existing.update(cx, |library, cx| {
                library.set_font(family, line_height, cx);
                library.open(tab_id, cx);
            });
            cx.notify();
            return;
        }
        let services = self.factory.sessions.services();
        let backend: Arc<dyn backend::LogLibraryBackend> =
            Arc::new(backend::LiveLogLibraryBackend::new(services));
        let locale = self.ui.locale.clone();
        let theme = self.ui.theme;
        let palette = self.factory.theme.terminal_palette();
        let root = cx.weak_entity();
        let close: LogCloseCallback = Rc::new(move |window, cx| {
            let root = root.clone();
            // Deferring the update keeps the close from re-entrantly leasing
            // the prototype while the library is still inside its own update.
            window.defer(cx, move |window, cx| {
                let Some(root) = root.upgrade() else {
                    return;
                };
                root.update(cx, |prototype, cx| {
                    prototype.close_log_library(window, cx);
                });
            });
        });
        let library = cx.new(|cx| LogLibrary::new(backend, locale, theme, palette, close, cx));
        self.log_library = Some(library.clone());
        library.update(cx, |library, cx| {
            library.set_font(family, line_height, cx);
            library.open(tab_id, cx);
        });
        cx.notify();
    }

    /// Drops the overlay after the library restored the window's focus.
    fn close_log_library(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.log_library.take().is_some() {
            cx.notify();
        }
    }

    /// The library at the window root, while it is open.
    pub(in crate::app::window) fn log_library_overlay(&self) -> Option<AnyElement> {
        self.log_library
            .as_ref()
            .map(|library| library.clone().into_any_element())
    }

    /// The window's key handler: an open library blocks workspace shortcuts.
    ///
    /// Escape closes it; other keys pass through so the library's own filter
    /// input can handle typing without workspace shortcuts intercepting behind
    /// the overlay.
    pub(in crate::app::window) fn workspace_key_with_log_library(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(library) = self.log_library.clone() else {
            self.workspace_key(event, window, cx);
            return;
        };
        if event.keystroke.key == "escape" {
            let (consumed, closed) = library.update(cx, |library, cx| {
                let consumed = library.handle_key(event, window, cx);
                (consumed, !library.is_open())
            });
            if closed {
                self.close_log_library(window, cx);
            }
            if consumed {
                window.prevent_default();
                cx.stop_propagation();
            }
        }
    }
}
