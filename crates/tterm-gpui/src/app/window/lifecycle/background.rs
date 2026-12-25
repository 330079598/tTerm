//! Close and quit requests from the core's background services.
//!
//! Every production close entry—the title bar, the native window button and
//! the system quit chord—delegates to the core's shared `close_behavior`
//! policy. The window records the resulting prompt, shows it, and answers the
//! same shared state machines the native routes use. `WillQuit` is the only
//! path into the final save, so answering "quit" cannot skip the exit guard.

use gpui_kit::{AnyWindowHandle, App, Context, Entity, FocusHandle, Window};
use tterm_core::app_context;
use tterm_core::background;
use tterm_core::background::exit_guard;
use tterm_core::events::AppEvent;
use tterm_core::events::background::{BackgroundEvent, QuitBlockers};

use super::super::Prototype;

mod dialog;
mod remember;

/// The answer the user picked in the close or quit panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum Action {
    Cancel,
    Quit,
    Background,
}

impl Action {
    #[cfg(test)]
    fn parse(value: &str) -> Option<Self> {
        match value {
            "cancel" => Some(Self::Cancel),
            "quit" => Some(Self::Quit),
            "background" => Some(Self::Background),
            _ => None,
        }
    }
}

/// Which shared prompt the panel is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum Request {
    Close,
    Quit,
}

/// What each ask holds while the user has not answered it.
///
/// A request of either kind is recorded at most once. The core never asks
/// again while its own prompt is open, and a repeated ask must not replace
/// what a prompt is already showing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app::window) struct PendingRequests {
    /// A window close waits for the user's answer.
    pub(in crate::app::window) close: bool,
    /// A quit would end this, and the exit guard holds it until answered.
    pub(in crate::app::window) quit: Option<QuitBlockers>,
}

/// The pending work an answer cleared, for the caller that runs its effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) struct Resolution {
    pub(in crate::app::window) close: bool,
    pub(in crate::app::window) quit: bool,
    pub(in crate::app::window) action: Action,
}

impl PendingRequests {
    /// Records a close or quit request and reports whether the event was one;
    /// every other event keeps its existing route.
    pub(in crate::app::window) fn record(&mut self, event: &AppEvent) -> bool {
        match event {
            AppEvent::Background(BackgroundEvent::CloseRequested) => self.close = true,
            AppEvent::Background(BackgroundEvent::QuitRequested(blockers)) => {
                self.quit.get_or_insert_with(|| blockers.clone());
            }
            _ => return false,
        }
        true
    }

    /// Whether the panel has anything to ask.
    pub(in crate::app::window) fn is_pending(&self) -> bool {
        self.close || self.quit.is_some()
    }

    /// The prompt the panel shows, with the quit guard taking precedence when
    /// both asks arrived. One answer still clears both.
    pub(in crate::app::window) fn request(&self) -> Option<Request> {
        if self.quit.is_some() {
            Some(Request::Quit)
        } else if self.close {
            Some(Request::Close)
        } else {
            None
        }
    }

    /// Clears the pending ask once. A missing request or a repeated answer
    /// returns `None`, so the side effect cannot run twice.
    pub(in crate::app::window) fn take(&mut self, action: Action) -> Option<Resolution> {
        if !self.is_pending() {
            return None;
        }
        let close = self.close;
        let quit = self.quit.is_some();
        self.close = false;
        self.quit = None;
        Some(Resolution {
            close,
            quit,
            action,
        })
    }

    #[cfg(test)]
    fn take_id(&mut self, action: &str) -> Option<Resolution> {
        self.take(Action::parse(action)?)
    }
}

/// Focus handles for the modal controls. They stay stable across renders so
/// Tab, Enter and Space operate the same buttons the pointer does.
pub(in crate::app::window) struct DialogFocus {
    pub(in crate::app::window) dialog: FocusHandle,
    pub(in crate::app::window) cancel: FocusHandle,
    pub(in crate::app::window) quit: FocusHandle,
    pub(in crate::app::window) background: FocusHandle,
    pub(in crate::app::window) remember: FocusHandle,
    pub(in crate::app::window) retry: FocusHandle,
}

/// The window's close and quit protection state.
pub(in crate::app::window) struct BackgroundState {
    pub(in crate::app::window) pending: PendingRequests,
    pub(in crate::app::window) remember: bool,
    pub(in crate::app::window) saving: bool,
    pub(in crate::app::window) save_error: Option<String>,
    pub(in crate::app::window) retry_action: Option<Action>,
    /// A `WillQuit` is waiting for the window that must run the final save.
    will_quit: bool,
    /// The first `WillQuit` was already routed; later copies are duplicates.
    will_quit_handled: bool,
    target_window: Option<AnyWindowHandle>,
    pub(in crate::app::window) focus: DialogFocus,
    pub(in crate::app::window) restore_focus: Option<FocusHandle>,
    pub(in crate::app::window) focus_initialized: bool,
    #[cfg(test)]
    pub(in crate::app::window) test_unuploaded_files: Vec<String>,
}

impl BackgroundState {
    pub(in crate::app::window) fn new(cx: &mut Context<Prototype>) -> Self {
        Self {
            pending: PendingRequests::default(),
            remember: false,
            saving: false,
            save_error: None,
            retry_action: None,
            will_quit: false,
            will_quit_handled: false,
            target_window: None,
            focus: DialogFocus {
                // The dialog itself bounds the tab cycle; only its controls
                // are stops the user can reach.
                dialog: cx.focus_handle().tab_stop(false),
                cancel: cx.focus_handle().tab_stop(true),
                quit: cx.focus_handle().tab_stop(true),
                background: cx.focus_handle().tab_stop(true),
                remember: cx.focus_handle().tab_stop(true),
                retry: cx.focus_handle().tab_stop(true),
            },
            restore_focus: None,
            focus_initialized: false,
            #[cfg(test)]
            test_unuploaded_files: Vec::new(),
        }
    }

    /// Records a close, quit or final-save request. A repeated `WillQuit`
    /// after the first one was routed is still consumed so it cannot reach
    /// the session routes.
    pub(in crate::app::window) fn record(&mut self, event: &AppEvent) -> bool {
        if matches!(event, AppEvent::Background(BackgroundEvent::WillQuit)) {
            if !self.will_quit_handled {
                self.will_quit = true;
            }
            return true;
        }
        let was_pending = self.pending.is_pending();
        if !self.pending.record(event) {
            return false;
        }
        if !was_pending {
            self.remember = false;
            self.save_error = None;
            self.retry_action = None;
            self.focus_initialized = false;
        }
        true
    }

    /// Remembers the window a `WillQuit` must close. The event loop never
    /// guesses: a request that arrived before the window existed stays
    /// pending until this runs.
    pub(in crate::app::window) fn attach_window(&mut self, handle: AnyWindowHandle) {
        self.target_window = Some(handle);
    }

    /// Takes the first `WillQuit` once the real target window is known.
    pub(in crate::app::window) fn take_will_quit_for_target(&mut self) -> Option<AnyWindowHandle> {
        if !self.will_quit || self.will_quit_handled {
            return None;
        }
        let handle = self.target_window?;
        self.will_quit = false;
        self.will_quit_handled = true;
        Some(handle)
    }

    /// Starts a new exit attempt after the user keeps working rather than
    /// retrying a failed final save, so the next `WillQuit` routes again.
    pub(in crate::app::window) fn rearm_after_cancel(&mut self) {
        self.will_quit = false;
        self.will_quit_handled = false;
    }

    #[cfg(test)]
    fn will_quit_is_pending(&self) -> bool {
        self.will_quit && !self.will_quit_handled
    }
}

/// Installs the native close callback for the workspace window.
///
/// The callback always prevents GPUI from closing the window on its own. The
/// core's close policy either asks for an answer or quits through the shared
/// save path, and an answer removes the window through `begin_close`.
pub(in crate::app::window) fn install_close_handler(
    window: &mut Window,
    cx: &mut App,
    root: Entity<Prototype>,
) {
    let close_root = root.clone();
    window.on_window_should_close(cx, move |_, cx| {
        // Never let GPUI remove the window on the platform's own schedule:
        // the shared quit or final-save path does it after the user answers.
        close_root.update(cx, |prototype, cx| {
            prototype.handle_close_requested(cx);
        });
        false
    });
    let handle = window.window_handle();
    root.update(cx, |prototype, _| {
        prototype.background.attach_window(handle)
    });
    if root
        .update(cx, |prototype, _| {
            prototype.background.take_will_quit_for_target()
        })
        .is_some()
    {
        root.update(cx, |prototype, cx| {
            prototype.begin_close(window, cx);
        });
    }
}

/// Delegates one close to the core while keeping the native window open.
fn delegate_close(context: &background::BackgroundContext) -> bool {
    background::on_close_requested(context)
}

impl Prototype {
    /// Routes a production close through the core's shared `close_behavior`
    /// policy. The window stays open until an answer saves and removes it.
    pub(in crate::app::window) fn handle_close_requested(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let context = self.background_context(cx);
        let prevent = delegate_close(&context);
        cx.notify();
        prevent
    }

    /// Routes an explicit quit, such as Cmd+Q, through the core's shared exit
    /// policy instead of `close_behavior`. A tray preference therefore cannot
    /// turn the quit into a minimize, while blockers still hold it for
    /// confirmation before the final save.
    pub(in crate::app::window) fn handle_quit_requested(&mut self, cx: &mut Context<Self>) {
        let context = self.background_context(cx);
        background::resolve_close(&context, "quit");
        cx.notify();
    }

    /// Builds the core close and exit context from the live services.
    ///
    /// The unsaved files are every remote file the external editor still holds,
    /// every built-in drawer editor with changes the server has not seen, and
    /// every remote editor tab with such changes, so a quit guard names all of
    /// them before anything is lost.
    pub(in crate::app::window) fn background_context(
        &self,
        cx: &App,
    ) -> background::BackgroundContext {
        let services = self.factory.sessions.services();
        let live = tterm_core::sftp::internal::api::external::unuploaded_files(
            &services.sftp.external_edit,
        );
        #[cfg(test)]
        let mut unuploaded = if self.background.test_unuploaded_files.is_empty() {
            live
        } else {
            self.background.test_unuploaded_files.clone()
        };
        #[cfg(not(test))]
        let mut unuploaded = live;
        if let Some(drawer) = &self.ui.sftp_drawer {
            // A file can be open in both editors, so a name the external list
            // already holds is not repeated in the quit prompt.
            for name in drawer.read(cx).unsaved_remote_edit_filenames() {
                if !unuploaded.contains(&name) {
                    unuploaded.push(name);
                }
            }
        }
        // An editor tab keeps its text itself, so its unsaved files are not in
        // the drawer's list and must be named here, whatever tab opened them.
        for name in self.remote_editors.unsaved_file_names(cx) {
            if !unuploaded.contains(&name) {
                unuploaded.push(name);
            }
        }
        app_context::background(&services, unuploaded)
    }

    /// Whether the close or quit confirmation owns the keyboard.
    pub(in crate::app::window) fn background_modal_active(&self) -> bool {
        self.background.pending.is_pending() || self.close_error.is_some()
    }

    /// Leaves a failed final save open and re-arms both exit guards, so the
    /// next quit checks the current blockers and can route a new `WillQuit`.
    pub(in crate::app::window) fn continue_after_failed_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_error.take().is_none() {
            return;
        }
        self.background.rearm_after_cancel();
        let services = self.factory.sessions.services();
        services.app.exit_guard.rearm();
        self.close_background_modal(window, cx);
        cx.notify();
    }

    /// Runs the answer the user chose and clears the prompt first, so a
    /// second click cannot repeat the same side effect. A close panel answers
    /// through the shared quit policy; the guard itself only offers cancel and
    /// quit, and its quit goes through `WillQuit` into `begin_close`.
    pub(in crate::app::window) fn perform_background_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resolution) = self.background.pending.take(action) else {
            return;
        };
        let context = self.background_context(cx);
        let services = self.factory.sessions.services();
        match action {
            Action::Cancel => {
                if resolution.close {
                    background::resolve_close(&context, "cancel");
                }
                if resolution.quit {
                    services.app.exit_guard.cancel();
                }
            }
            Action::Quit => {
                if resolution.quit {
                    if resolution.close {
                        // The guard owns this decision; drop the older close
                        // prompt instead of leaving it armed.
                        background::resolve_close(&context, "cancel");
                    }
                    exit_guard::confirm(&services.app.exit_guard, &app_context::quit(&services));
                } else {
                    // The close panel asks the same shared policy as the
                    // native close. When blockers exist this emits
                    // `QuitRequested`; otherwise the process asks the window
                    // to save through `WillQuit`.
                    background::resolve_close(&context, "quit");
                }
            }
            Action::Background => {
                if resolution.quit {
                    services.app.exit_guard.cancel();
                }
                if resolution.close {
                    background::resolve_close(&context, "tray");
                }
            }
        }
        self.close_background_modal(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
