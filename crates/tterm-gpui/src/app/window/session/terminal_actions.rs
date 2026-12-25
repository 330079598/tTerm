//! The terminal pane's own actions.
//!
//! The pane's context menu and the workspace keymap both call these, so a row
//! and its chord cannot do different things. Every action that changes the
//! model also tells the pane to redraw, because a model change does not ask
//! for a frame by itself. The two actions that outlive the gesture — the
//! console reset and the contents save — report through the window's toasts.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, ClipboardItem, Context, Entity, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::session_log::SaveTerminalContentsInput;
use tterm_core::shell_integration::ssh::ssh_shell_integration_enabled;
use tterm_core::workspace::tab::ConnectionType;
use tterm_terminal::terminal::Terminal;
use tterm_terminal_view::view::TerminalView;
use tterm_ui::components::toast::ToastVariant;

use super::super::Prototype;
use crate::app::binding::TabBinding;
use crate::app::injection::{InjectionPayload, InjectionScope};

/// Control-L, which only a shell waiting at its prompt reads as "redraw".
const REDRAW: &[u8] = b"\x0c";

/// The live session behind a tab, named the way the backend addresses it.
struct ResetTarget {
    binding: Rc<TabBinding>,
    /// The tab id the backend registered the session under.
    session_id: String,
    /// The generation that session belongs to.
    session_nonce: u32,
}

impl Prototype {
    /// Clears the scrollback, the visible screen and every command mark.
    pub(in crate::app::window) fn clear_terminal_history(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, model)) = self.pane(tab_id, cx) else {
            return;
        };
        model.clear_history();
        // The view keeps its own input bookkeeping, which a cleared buffer
        // invalidates: a live composition, the predicted echo and the link
        // under the pointer all pointed at rows that no longer exist.
        view.update(cx, |view, cx| view.clear(cx));
        self.clear_predictive_echo(tab_id, cx);
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
    }

    /// Recovers a terminal left garbled by stray control sequences.
    ///
    /// Mirrors `resetTerminal`: the model takes the soft reset, the local
    /// Windows console is reset off the UI thread, and then either the shell
    /// redraws itself for a prompt it is waiting at or the user is told the
    /// reset finished.
    pub(in crate::app::window) fn reset_terminal(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, model)) = self.pane(tab_id, cx) else {
            return;
        };
        // Read before anything is written: only a shell waiting at its prompt
        // takes Ctrl+L as "redraw" rather than as input.
        let at_prompt = model.is_at_prompt();
        model.soft_reset();
        view.update(cx, |view, cx| view.refresh_view(cx));
        let focus = view.read(cx).focus_handle();
        window.focus(&focus, cx);
        self.clear_predictive_echo(tab_id, cx);
        let needs_hint = self.reset_needs_integration_hint(tab_id, cx);
        match self.reset_target(tab_id) {
            Some(target) => self.reset_console(target, at_prompt, needs_hint, cx),
            // A tab that never got a session has no console to reset and no
            // shell to redraw; the soft reset above is all it can take.
            None if !at_prompt => self.report_reset_done(needs_hint, cx),
            None => {}
        }
    }

    /// Copies the last finished command's output and selects it.
    ///
    /// Returns whether a finished command had output to copy, so the chord
    /// stays with the shell when there is none.
    pub(in crate::app::window) fn copy_last_command_output(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((view, model)) = self.pane(tab_id, cx) else {
            return false;
        };
        let Some(text) = model.last_command_output_text() else {
            return false;
        };
        if text.is_empty() {
            let title = self.action_text(cx, keys::terminal_context::COMMAND_OUTPUT_EMPTY);
            self.push_toast(ToastVariant::Default, title, None, cx);
            return true;
        }
        model.select_last_command_output();
        view.update(cx, |view, cx| view.refresh_view(cx));
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    /// Scrolls the previous prompt to the top of the viewport.
    pub(in crate::app::window) fn scroll_to_previous_command(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.scroll_to_command(tab_id, true, cx)
    }

    /// Scrolls the next prompt to the top of the viewport.
    pub(in crate::app::window) fn scroll_to_next_command(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        self.scroll_to_command(tab_id, false, cx)
    }

    /// Jumps one prompt back or forward, reporting whether any is known.
    ///
    /// Without a prompt the key keeps going to the shell, which is what a
    /// shell bound to the same chord expects.
    fn scroll_to_command(&mut self, tab_id: usize, previous: bool, cx: &mut Context<Self>) -> bool {
        let Some((view, model)) = self.pane(tab_id, cx) else {
            return false;
        };
        let jumped = if previous {
            model.scroll_to_previous_prompt()
        } else {
            model.scroll_to_next_prompt()
        };
        if jumped {
            view.update(cx, |view, cx| view.refresh_view(cx));
        }
        jumped
    }

    /// Saves the terminal's text, scrollback included, to a file the user picks.
    pub(in crate::app::window) fn save_terminal_contents(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, _)) = self.pane(tab_id, cx) else {
            return;
        };
        let contents = view.read(cx).model().buffer_text();
        let stem = self.contents_stem(tab_id, cx);
        let suggested = tterm_core::session_log::text_name::terminal_text_file_name(
            &stem,
            chrono::Local::now(),
        );
        let directory = save_directory();
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        let services = self.factory.sessions.services();
        cx.spawn_in(window, async move |prototype, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let result = save_contents(services, path.clone(), contents).await;
            let _ = cx.update(|_, app| {
                let _ = prototype.update(app, |prototype, cx| {
                    prototype.report_saved_contents(&path, result, cx);
                });
            });
        })
        .detach();
    }

    /// Opens the library's editor over the selected command.
    ///
    /// Returns whether there was a command to save, so Save Selected Command
    /// only consumes its chord when there is a selection.
    pub(in crate::app::window) fn save_selected_command(
        &mut self,
        tab_id: usize,
        selection: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = selection.or_else(|| {
            self.tabs
                .get(tab_id)
                .and_then(|tab| tab.view.read(cx).selection_text())
        });
        let Some(command) = selection.map(|text| text.trim().to_owned()) else {
            return false;
        };
        if command.is_empty() {
            return false;
        }
        let profile = self.library_profile(tab_id, cx);
        self.open_command_library_save_draft(&command, profile, window, cx)
    }

    /// Opens the command library with `query` already in its search field.
    pub(in crate::app::window) fn find_in_command_library(
        &mut self,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_command_library_with(query.as_deref(), window, cx);
    }

    /// Pauses or resumes the clicked pane's keyword highlighting.
    ///
    /// The state belongs to the view, so a split card's other panes keep
    /// drawing their highlights.
    pub(in crate::app::window) fn toggle_tab_keyword_highlight(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.tabs.get(tab_id).map(|tab| tab.view.clone()) else {
            return;
        };
        view.update(cx, |view, cx| {
            let paused = !view.is_keyword_highlight_paused();
            view.set_keyword_highlight_paused(paused, cx);
        });
    }

    /// The model and the pane `tab_id` draws, when the tab still exists.
    fn pane(&self, tab_id: usize, cx: &App) -> Option<(Entity<TerminalView>, Arc<Terminal>)> {
        let view = self.tabs.get(tab_id)?.view.clone();
        let model = view.read(cx).model();
        Some((view, model))
    }

    /// The live session a reset asks the backend to reset.
    fn reset_target(&self, tab_id: usize) -> Option<ResetTarget> {
        let binding = self.tabs.get(tab_id)?.binding.clone()?;
        let session_nonce = binding.session()?.session_nonce();
        Some(ResetTarget {
            session_id: binding.tab_id().to_owned(),
            binding,
            session_nonce,
        })
    }

    /// Whether a reset must point the user at shell integration.
    ///
    /// Without it an SSH session can never tell it is at a prompt, so the
    /// hint says where to turn it on; a local shell never needs the hint.
    fn reset_needs_integration_hint(&self, tab_id: usize, cx: &App) -> bool {
        let Some(connection) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.saved.connection.as_ref())
        else {
            return false;
        };
        if connection.connection_type != Some(ConnectionType::Ssh) {
            return false;
        }
        let setting = self.factory.config.read(cx).config().ssh_shell_integration;
        !ssh_shell_integration_enabled(connection.ssh_shell_integration, setting)
    }

    /// Resets the console behind the session, then redraws or reports.
    ///
    /// The console reset is the backend's work, so it runs on the shared
    /// runtime and the window keeps painting while it completes.
    fn reset_console(
        &self,
        target: ResetTarget,
        at_prompt: bool,
        needs_hint: bool,
        cx: &mut Context<Self>,
    ) {
        let services = self.factory.sessions.services();
        let worker = Arc::clone(&services);
        // Read here, on the thread that asked for the reset: the backend call
        // below runs on the shared runtime, where no stub is in scope.
        #[cfg(test)]
        let stubbed = console_reset_stub::take();
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let ResetTarget {
            binding,
            session_id,
            session_nonce,
        } = target;
        services.shared.runtime.spawn(async move {
            #[cfg(test)]
            if let Some(result) = stubbed {
                let _ = sender.send(result);
                return;
            }
            let result = worker.reset_pty_console(session_id, session_nonce).await;
            let _ = sender.send(result);
        });
        cx.spawn(async move |prototype, cx| {
            let Ok(result) = receiver.await else {
                return;
            };
            let _ = prototype.update(cx, |prototype, cx| match result {
                // Characters already on screen were translated when they
                // were printed, so the shell's redraw replaces them instead.
                Ok(()) if at_prompt => prototype.write_redraw(&binding, session_nonce),
                Ok(()) => prototype.report_reset_done(needs_hint, cx),
                Err(error) => prototype.report_reset_failure(error, cx),
            });
        })
        .detach();
    }

    /// Types the redraw a shell waiting at its prompt takes for Ctrl+L.
    fn write_redraw(&self, binding: &Rc<TabBinding>, session_nonce: u32) {
        // The reset round trip can outlive the generation it was asked for,
        // and the bytes must never reach a shell that replaced it.
        if !self.binding_is_current(binding, session_nonce) {
            return;
        }
        if let Err(error) = binding.inject_input(
            InjectionPayload::RawBytes(REDRAW),
            InjectionScope::LocalOnly,
        ) {
            eprintln!("tterm-gpui: failed to ask the shell to redraw: {error}");
        }
    }

    /// Whether `binding` still draws its tab at `session_nonce`.
    fn binding_is_current(&self, binding: &Rc<TabBinding>, session_nonce: u32) -> bool {
        let Some(current) = self.tab_binding(binding.tab_id()) else {
            return false;
        };
        Rc::ptr_eq(&current, binding)
            && binding
                .session()
                .is_some_and(|session| session.session_nonce() == session_nonce)
    }

    /// Reports a finished reset, naming the shell integration setting when the
    /// session cannot tell it is at a prompt.
    fn report_reset_done(&self, needs_hint: bool, cx: &mut Context<Self>) {
        let title = self.action_text(cx, keys::terminal_context::RESET_DONE_TITLE);
        let description = self.action_text(cx, keys::terminal_context::RESET_DONE_DESCRIPTION);
        let description = if needs_hint {
            let hint = self.action_text(cx, keys::terminal_context::RESET_SHELL_INTEGRATION_HINT);
            format!("{description} {hint}")
        } else {
            description
        };
        self.push_toast(ToastVariant::Default, title, Some(description), cx);
    }

    /// Reports a console reset the backend could not finish.
    fn report_reset_failure(&self, error: String, cx: &mut Context<Self>) {
        let title = self.action_text(cx, keys::terminal_context::RESET_FAILED_TITLE);
        self.push_toast(ToastVariant::Destructive, title, Some(error), cx);
    }

    /// Reports the outcome of a contents save with the file it wrote.
    fn report_saved_contents(
        &self,
        path: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let (variant, key, description) = match result {
            Ok(()) => (
                ToastVariant::Default,
                keys::terminal_context::CONTENTS_SAVED,
                path.to_owned(),
            ),
            Err(error) => (
                ToastVariant::Destructive,
                keys::terminal_context::CONTENTS_SAVE_FAILED,
                error,
            ),
        };
        let title = self.action_text(cx, key);
        self.push_toast(variant, title, Some(description), cx);
    }

    /// The name the saved file starts with: the connection's, or the default.
    ///
    /// `terminal_text_file_name` makes the name safe for a file system, so the
    /// saved file exists on every platform the client runs on.
    fn contents_stem(&self, tab_id: usize, cx: &App) -> String {
        let fallback = self.action_text(cx, keys::terminal_context::CONTENTS_FILE_NAME);
        let Some(connection) = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.saved.connection.as_ref())
        else {
            return fallback;
        };
        connection
            .profile_name
            .clone()
            .or_else(|| connection.host.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(fallback)
    }

    /// One terminal action's label in the window's language.
    fn action_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a terminal action label: {error}");
            key.as_str().to_owned()
        })
    }
}

/// Writes the buffer to `path` off the UI thread.
async fn save_contents(
    services: Arc<AppServices>,
    path: String,
    contents: String,
) -> Result<(), String> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    services.shared.runtime.spawn(async move {
        let result =
            tterm_core::session_log::save_terminal_contents_service(SaveTerminalContentsInput {
                path,
                contents,
            })
            .await;
        let _ = sender.send(result);
    });
    receiver
        .await
        .unwrap_or_else(|_| Err("The save did not finish".to_owned()))
}

/// The folder the save dialog starts in: the home folder, or the working one.
///
/// A machine can have no home folder at all, which is why the working folder
/// is the fallback rather than an error.
fn save_directory() -> PathBuf {
    tterm_core::profiles::parser::paths::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// The console reset a test asks the window to report instead of the backend's.
///
/// The ConPTY helper is this executable, and under `cargo test` the executable
/// is the libtest harness, which rejects `--reset-console` and exits with an
/// error. A test therefore stubs the reset's result and still drives
/// everything above it: the soft reset, the redraw, the report and the
/// shell-integration hint.
#[cfg(test)]
pub(in crate::app::window) mod console_reset_stub {
    use std::cell::RefCell;

    thread_local! {
        /// The result the next reset started on this thread reports.
        static RESULT: RefCell<Option<Result<(), String>>> = const { RefCell::new(None) };
    }

    /// Makes the next console reset started on this thread report `result`.
    pub(in crate::app::window) fn set(result: Result<(), String>) {
        RESULT.with(|slot| *slot.borrow_mut() = Some(result));
    }

    /// The stubbed result, taken so only one reset is stubbed.
    pub(in crate::app::window) fn take() -> Option<Result<(), String>> {
        RESULT.with(|slot| slot.borrow_mut().take())
    }
}
