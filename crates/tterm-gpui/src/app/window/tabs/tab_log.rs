//! A running tab's session log: the rows that start or stop it and the mark a
//! recording tab carries.
//!
//! The backend writes the log bytes; this module only follows the
//! `recording_tab_ids` the log service reports, so a mark always shows what is
//! actually being written. Ported from `terminalLogRecording.ts` and
//! `TabLogIndicator.tsx`.

use std::collections::BTreeSet;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Role, StatefulInteractiveElement, div, px};
use tterm_core::events::session_log::{
    LogErrorPayload, LogErrorPhase, SessionLogEvent, TerminalLogStatus,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::session_log::{self, SetTerminalLogRecordingInput};
use tterm_ui::components::context_menu::MenuAction;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;

use crate::app::window::tabs::tab_context_menu::TabMenuTarget;
use crate::app::window::{Prototype, WindowTab};
use crate::locale::Locale;

#[cfg(test)]
mod tests;

/// The row that starts logging the card the menu opened on.
const START: &str = "log-start";
/// The row that stops it.
const STOP: &str = "log-stop";
/// The row that opens the log library on the card's session.
const VIEW_LOGS: &str = "log-view";

/// The tab ids the backend last reported as being logged.
///
/// The set is kept apart from the tabs themselves, as the WebView keeps it
/// apart from its tabs, so a status change cannot alter a session.
#[derive(Default)]
pub(in crate::app::window) struct TabLogRecording {
    tab_ids: BTreeSet<String>,
}

impl TabLogRecording {
    /// Replaces the set from a backend status and reports whether a mark
    /// changed, so a repeated status does not repaint the window.
    pub(in crate::app::window) fn apply(&mut self, status: &TerminalLogStatus) -> bool {
        let next: BTreeSet<String> = status.recording_tab_ids.iter().cloned().collect();
        if self.tab_ids == next {
            return false;
        }
        self.tab_ids = next;
        true
    }

    /// Whether any of a card's panes is being logged.
    pub(in crate::app::window) fn any_recording(&self, tab_ids: &[String]) -> bool {
        tab_ids.iter().any(|tab_id| self.tab_ids.contains(tab_id))
    }

    /// Whether one tab's session is being logged.
    fn is_recording(&self, tab_id: &str) -> bool {
        self.tab_ids.contains(tab_id)
    }
}

/// The log row state of a card: `None` while it has no session to log.
pub(in crate::app::window) fn row_state(prototype: &Prototype, entry: &WindowTab) -> Option<bool> {
    let binding = entry.binding.as_ref()?;
    Some(prototype.ui.tab_log.is_recording(binding.tab_id()))
}

/// The binding a log row acts on: the card the menu was opened on, never the
/// card that happens to be active when the row is pressed.
pub(in crate::app::window) fn log_target(
    prototype: &Prototype,
    target: TabMenuTarget,
) -> Option<String> {
    let TabMenuTarget::Session(tab) = target else {
        return None;
    };
    Some(
        prototype
            .tabs
            .get(tab)?
            .binding
            .as_ref()?
            .tab_id()
            .to_owned(),
    )
}

/// The start or stop row for a session card, followed by the row that opens
/// its logs in the library.
pub(in crate::app::window) fn menu_rows(locale: &Locale, recording: bool) -> Vec<MenuAction> {
    let (key, action) = if recording {
        (keys::terminal_log::STOP, STOP)
    } else {
        (keys::terminal_log::START, START)
    };
    vec![
        crate::app::window::tabs::tab_context_menu::row(
            crate::app::window::tabs::tab_context_menu::label(locale, key),
            action,
            // The tab menu has no record glyph, and a wrong one would read as a
            // different action.
            None,
            None,
        ),
        crate::app::window::tabs::tab_context_menu::row(
            crate::app::window::tabs::tab_context_menu::label(locale, keys::log_library::VIEW_LOGS),
            VIEW_LOGS,
            None,
            None,
        ),
    ]
}

impl Prototype {
    /// Reads the status once when the window opens, so a session that was
    /// already recording carries its mark before the next status arrives.
    pub(in crate::app::window) fn refresh_tab_log_status(&mut self, cx: &mut Context<Self>) {
        let services = self.factory.sessions.services();
        let app = tterm_core::connection_context::log(&services);
        let state = Arc::clone(&services.app.session_log);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        services.shared.runtime.spawn_blocking(move || {
            let _ = sender.send(session_log::get_terminal_log_status_service(app, state));
        });
        cx.spawn(async move |prototype, cx| {
            // A status that cannot be read leaves the marks as they are; the
            // backend reports the failure through its error event.
            let Ok(Ok(status)) = receiver.await else {
                return;
            };
            let _ = prototype.update(cx, |prototype, cx| {
                if prototype.ui.tab_log.apply(&status) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Applies one session-log event: a status moves the tab marks and an
    /// error becomes a toast, as both do in the Tauri client.
    pub(in crate::app::window) fn handle_session_log_event(
        &mut self,
        event: &SessionLogEvent,
        cx: &mut Context<Self>,
    ) {
        // The open Logging page shows the manager's figures, so it follows the
        // same event the tab marks do.
        self.ui
            .settings_page
            .update(cx, |page, cx| page.apply_session_log_event(event, cx));
        match event {
            SessionLogEvent::Status(status) => {
                if self.ui.tab_log.apply(status) {
                    cx.notify();
                }
                // The open library lists the recordings the status reports, so
                // it refreshes without being reopened.
                if let Some(library) = self.log_library.clone() {
                    library.update(cx, |library, cx| library.on_status_changed(cx));
                }
            }
            SessionLogEvent::Error(error) => self.report_tab_log_error(error, cx),
        }
    }

    /// Runs the start or stop row when the activated row is one, or opens the
    /// library on the card's session for the view row.
    pub(in crate::app::window) fn run_tab_log_action(
        &mut self,
        target: TabMenuTarget,
        action: &str,
        cx: &mut Context<Self>,
    ) {
        if action == VIEW_LOGS {
            let Some(tab_id) = log_target(self, target) else {
                return;
            };
            self.open_log_library(Some(tab_id), cx);
            return;
        }
        let recording = match action {
            START => true,
            STOP => false,
            _ => return,
        };
        self.set_menu_tab_logging(target, recording, cx);
    }

    /// Starts or stops the log of the card the menu opened on.
    ///
    /// The card's session is looked up again here, so a menu left open while
    /// its tab closed never acts on whichever tab holds that id now.
    fn set_menu_tab_logging(
        &mut self,
        target: TabMenuTarget,
        recording: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = log_target(self, target) else {
            return;
        };
        self.set_tab_log_recording(tab_id, recording, cx);
    }

    /// Starts or stops one tab's log on the shared runtime and reports the
    /// backend's answer.
    fn set_tab_log_recording(&mut self, tab_id: String, recording: bool, cx: &mut Context<Self>) {
        let services = self.factory.sessions.services();
        let app = tterm_core::connection_context::log(&services);
        let (sender, receiver) = tokio::sync::oneshot::channel();
        services.shared.runtime.spawn(async move {
            let result = session_log::set_terminal_log_recording_service(
                app,
                SetTerminalLogRecordingInput { tab_id, recording },
            )
            .await;
            let _ = sender.send(result);
        });
        cx.spawn(async move |prototype, cx| {
            let Ok(result) = receiver.await else {
                return;
            };
            let _ = prototype.update(cx, |prototype, cx| match result {
                Ok(status) => {
                    if prototype.ui.tab_log.apply(&status) {
                        cx.notify();
                    }
                }
                Err(error) => prototype.report_tab_log_failure(recording, error, cx),
            });
        })
        .detach();
    }

    /// Shows why a log could not be started or stopped.
    fn report_tab_log_failure(&mut self, recording: bool, error: String, cx: &mut Context<Self>) {
        let key = if recording {
            keys::terminal_log::START_FAILED
        } else {
            keys::terminal_log::STOP_FAILED
        };
        let title = self.tab_log_text(cx, key);
        self.push_toast(ToastVariant::Destructive, title, Some(error), cx);
    }

    /// Shows why a running session's log failed, before the session itself
    /// could start it or while writing it.
    fn report_tab_log_error(&mut self, error: &LogErrorPayload, cx: &mut Context<Self>) {
        let key = match error.phase {
            Some(LogErrorPhase::Start) => keys::terminal_log::SESSION_FAILED,
            _ => keys::terminal_log::WRITE_FAILED,
        };
        let title = self.tab_log_text(cx, key);
        self.push_toast(
            ToastVariant::Destructive,
            title,
            Some(error.message.clone()),
            cx,
        );
    }

    /// One logging label in the window's language.
    fn tab_log_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a session log label: {error}");
            key.as_str().to_owned()
        })
    }

    /// The ring a card carries while one of its sessions is being logged.
    pub(in crate::app::window) fn render_tab_log_indicator(
        &self,
        id: usize,
        pane_ids: &[usize],
        cx: &App,
    ) -> Option<AnyElement> {
        let binding_ids = self.card_binding_ids(id, pane_ids);
        if !self.ui.tab_log.any_recording(&binding_ids) {
            return None;
        }
        let label = self.tab_log_text(cx, keys::terminal_log::TAB_RECORDING);
        let destructive = hsla(self.ui.theme.colors.destructive, 1.);
        Some(
            div()
                .id(("tab-log-recording", id))
                .debug_selector(move || format!("tab-log-recording-{id}"))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(8.))
                .h(px(8.))
                .rounded_full()
                .border(px(1.5))
                .border_color(destructive)
                .role(Role::Image)
                .aria_label(label)
                .child(div().w(px(3.)).h(px(3.)).rounded_full().bg(destructive))
                .into_any_element(),
        )
    }
}
