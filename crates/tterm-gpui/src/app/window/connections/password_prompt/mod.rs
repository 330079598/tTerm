//! Password prompts: the feedback beside the cursor and the saved-password bar.
//!
//! Ported from `PasswordPrompt.tsx`, `passwordPromptLayout.ts`,
//! `savedPasswordPrompts.ts` and `useCapsLockNotice.ts`.
//!
//! The pure layout lives in [`layout`], the per-tab state machine in
//! [`controller`], and the two overlays in [`overlay`] and [`bar`]. This module
//! ties them to the window: the output wake checks the cursor line, the input
//! observer counts typed characters, and the tab strip shows when a tab waits
//! for a password.

mod bar;
pub(in crate::app::window) mod controller;
mod layout;
mod overlay;
#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{App, Context, Window};
use tokio::sync::mpsc;
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::saved_password_prompts::{
    PromptConnection, PromptConnectionKind, SavedPasswordPromptAction, SudoPasswordSource,
};
use tterm_core::services::AppServices;
use tterm_core::ssh::store::now_unix_ms;
use tterm_ui::components::toast::ToastVariant;

use self::controller::{
    LiveSudoPasswordBackend, PasswordPromptController, SavedPasswordWrite, SourceLookup,
    SudoPasswordBackend,
};
use crate::app::binding::TabBinding;
use crate::app::injection::{InjectionPayload, InjectionScope};
use crate::app::window::Prototype;

/// What one tab hands its password-prompt controller when a generation opens.
pub(in crate::app::window) struct AttachOptions<'a> {
    /// The window's internal tab identifier.
    pub tab: usize,
    /// The tab's current session binding.
    pub binding: &'a TabBinding,
    /// The connection to read the saved password from. The window leaves it
    /// `None`, which derives SSH details from the binding; a test names a
    /// saved profile here without opening a server.
    pub connection: Option<PromptConnection>,
    /// The generation the controller follows.
    pub session_nonce: u32,
    /// The configuration the patterns and the feedback switch come from.
    pub config: &'a AppConfig,
}

/// Builds the controller of a new generation over the live backend.
pub(in crate::app::window) fn attach_password_prompt(
    options: AttachOptions<'_>,
    services: Arc<AppServices>,
    cx: &mut Context<Prototype>,
) -> PasswordPromptController {
    let backend: Arc<dyn SudoPasswordBackend> = Arc::new(LiveSudoPasswordBackend::new(services));
    attach_password_prompt_with_backend(options, backend, cx)
}

/// Builds the controller of a new generation and observes its input.
///
/// The observer is registered next to AgentResume's rather than in its place,
/// so the resume controller keeps seeing the bytes it stops on. A test hands
/// in its own backend, so the prompt, lookup, fill and rejection sequence runs
/// without a server.
pub(in crate::app::window) fn attach_password_prompt_with_backend(
    options: AttachOptions<'_>,
    backend: Arc<dyn controller::SudoPasswordBackend>,
    cx: &mut Context<Prototype>,
) -> PasswordPromptController {
    let AttachOptions {
        tab,
        binding,
        connection,
        session_nonce,
        config,
    } = options;
    let connection =
        connection.unwrap_or_else(|| prompt_connection(binding.sftp_connection().as_ref()));
    let mut controller = PasswordPromptController::new(
        binding.tab_id().to_string(),
        session_nonce,
        connection,
        backend,
        config,
    );
    if let Some(session) = binding.session() {
        let (sender, mut receiver) = mpsc::unbounded_channel::<(Vec<u8>, Option<u64>)>();
        let observer_session = Arc::clone(&session);
        let observer = Arc::new(move |bytes: &[u8]| {
            if bytes.is_empty() {
                return;
            }
            let input_line_feeds = observer_session
                .counts_line_feeds()
                .then(|| observer_session.line_feeds());
            let _ = sender.send((bytes.to_vec(), input_line_feeds));
        });
        let input_observer = session.add_input_observer(observer);
        controller.set_input_observer(Arc::clone(&session), input_observer);
        cx.spawn(async move |prototype, cx| {
            while let Some((bytes, input_line_feeds)) = receiver.recv().await {
                let updated = prototype.update(cx, |prototype, cx| {
                    prototype.type_at_password_prompt_at(tab, &bytes, input_line_feeds, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
        // A hidden tab keeps parsing output, so its prompt is checked from a
        // wake that does not depend on a view showing the session.
        let mut prompts = session.subscribe_prompts();
        cx.spawn(async move |prototype, cx| {
            while prompts.changed().await {
                prompts.acknowledge();
                let updated = prototype.update(cx, |prototype, cx| {
                    prototype.observe_password_prompt_output(tab, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    controller
}

/// The current Unix time in milliseconds, as the prompt rules count them.
fn password_prompt_now_ms() -> u64 {
    u64::try_from(now_unix_ms()).unwrap_or(0)
}

/// A controller for a tab whose session never started.
///
/// Nothing can wait at a prompt in a dead generation, so this only keeps the
/// tab's shape uniform.
pub(in crate::app::window) fn idle_password_prompt(
    tab_id: String,
    session_nonce: u32,
    services: Arc<AppServices>,
    config: &AppConfig,
) -> PasswordPromptController {
    PasswordPromptController::new(
        tab_id,
        session_nonce,
        PromptConnection::default(),
        Arc::new(LiveSudoPasswordBackend::new(services)),
        config,
    )
}

/// The connection fields a saved-password prompt reads from the session.
pub(in crate::app::window) fn prompt_connection(
    connection: Option<&PtyConnectionOptions>,
) -> PromptConnection {
    let Some(connection) = connection else {
        return PromptConnection::default();
    };
    PromptConnection {
        kind: match connection.connection_type.as_deref() {
            Some("ssh") => PromptConnectionKind::Ssh,
            None | Some("terminal") => PromptConnectionKind::Terminal,
            _ => PromptConnectionKind::Other,
        },
        username: connection.username.clone(),
        profile_id: connection.profile_id.clone(),
        profile_name: connection.profile_name.clone(),
        login_script: None,
    }
}

impl crate::app::window::TabFactory {
    /// Attaches the password-prompt controller a new generation needs.
    ///
    /// The tab keeps the controller for as long as its generation, and the
    /// controller stops observing the session when it is dropped.
    pub(in crate::app::window) fn password_prompt(
        &self,
        tab: usize,
        binding: &TabBinding,
        session_nonce: u32,
        config: &AppConfig,
        cx: &mut Context<Prototype>,
    ) -> PasswordPromptController {
        attach_password_prompt(
            AttachOptions {
                tab,
                binding,
                connection: None,
                session_nonce,
                config,
            },
            self.sessions.services(),
            cx,
        )
    }
}

impl Prototype {
    /// Checks the line under an SSH tab's cursor after its output was parsed.
    ///
    /// Checks coalesced SSH output even in hidden tabs. A prompt can arrive
    /// separately from the preceding line feed.
    pub(in crate::app::window) fn observe_password_prompt_output(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let actions = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            let Some(binding) = tab.binding.clone() else {
                return;
            };
            if !binding.is_ssh() {
                return;
            }
            let Some(session) = binding.session() else {
                return;
            };
            let line_feeds = session.line_feeds();
            let context = session.model().prompt_context();
            tab.password_prompt.check_line_with_context(
                line_feeds,
                &context.line,
                &context.preceding_lines,
                password_prompt_now_ms(),
            )
        };
        if !actions.is_empty() {
            self.dispatch_password_prompt_actions(tab_id, actions, cx);
        }
    }

    /// Counts what the user typed at a waiting password prompt.
    ///
    /// Replies the terminal itself sends start with ESC and are not typing, exactly
    /// as `terminalInput.ts` decides.
    fn type_at_password_prompt_at(
        &mut self,
        tab_id: usize,
        bytes: &[u8],
        input_line_feeds: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if bytes.first() == Some(&0x1b) {
            return;
        }
        let data = String::from_utf8_lossy(bytes);
        let actions = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            if !tab.password_prompt.is_at_password_prompt() {
                return;
            }
            tab.password_prompt
                .type_at_prompt_at(&data, input_line_feeds)
        };
        if !actions.is_empty() {
            self.dispatch_password_prompt_actions(tab_id, actions, cx);
        }
    }

    /// Sends the offered saved password of a tab, if it has one.
    ///
    /// Returns whether the prompt owns the chord. Even without an offer,
    /// forwarding it as Enter could submit a partially typed password.
    pub(in crate::app::window) fn fill_saved_password(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return false;
        };
        let request = tab.password_prompt.fill();
        if !request.filled {
            return tab.password_prompt.is_at_password_prompt();
        }
        self.dispatch_password_prompt_actions(tab_id, request.actions, cx);
        true
    }

    /// Closes the offer and leaves the user to type the password.
    pub(in crate::app::window) fn dismiss_saved_password_prompt(
        &mut self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) {
        let actions = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            tab.password_prompt.dismiss()
        };
        if !actions.is_empty() {
            self.dispatch_password_prompt_actions(tab_id, actions, cx);
        }
    }

    /// Performs the side effects one prompt action asks for.
    fn dispatch_password_prompt_actions(
        &mut self,
        tab_id: usize,
        actions: Vec<SavedPasswordPromptAction>,
        cx: &mut Context<Self>,
    ) {
        for action in actions {
            match action {
                SavedPasswordPromptAction::Show(_) | SavedPasswordPromptAction::OfferChanged(_) => {
                    cx.notify();
                }
                SavedPasswordPromptAction::TabPrompt(waiting) => {
                    if let Some(binding) = self.tab_binding_of(tab_id) {
                        binding.set_password_prompt(waiting);
                    }
                    if waiting {
                        // A prompt that masks its input would draw the typed
                        // keys where the password is, so nothing may stay
                        // predicted over its row.
                        self.clear_predictive_echo(tab_id, cx);
                    }
                    // The prompt may also have opened while the tab is in
                    // sight, which is where the Caps Lock notice starts.
                    cx.notify();
                }
                SavedPasswordPromptAction::SensitivePrompt => {
                    // Stopping the broadcast may raise the panel's toast, and
                    // that hook updates this window: the effect queue runs the
                    // stop after this update returns, so the window is never
                    // borrowed twice.
                    if let Some(binding) = self.tab_binding_of(tab_id) {
                        let session_tab_id = binding.tab_id().to_owned();
                        let manager = self.ui.broadcast.manager.clone();
                        cx.defer(move |cx| {
                            manager.update(cx, |manager, cx| {
                                manager.handle_sensitive_prompt(&session_tab_id, cx);
                            });
                        });
                    }
                }
                SavedPasswordPromptAction::LookupSource {
                    check_id,
                    profile_id,
                    profile_name,
                    ..
                } => {
                    let Some(backend) = self.password_prompt_backend(tab_id) else {
                        continue;
                    };
                    cx.spawn(async move |prototype, cx| {
                        let result = backend
                            .lookup_source(SourceLookup {
                                profile_id,
                                profile_name,
                            })
                            .await;
                        let _ = prototype.update(cx, |prototype, cx| {
                            prototype.resolve_password_prompt_source(tab_id, check_id, result, cx);
                        });
                    })
                    .detach();
                }
                SavedPasswordPromptAction::FillThroughCommand {
                    tab_id: session_tab_id,
                    session_nonce,
                    profile_id,
                    profile_name,
                    prompt,
                } => {
                    let Some(backend) = self.password_prompt_backend(tab_id) else {
                        continue;
                    };
                    let session_nonce = u32::try_from(session_nonce).unwrap_or(u32::MAX);
                    let written_prompt = prompt.clone();
                    cx.spawn(async move |prototype, cx| {
                        let result = backend
                            .write_saved_password(SavedPasswordWrite {
                                tab_id: session_tab_id,
                                session_nonce,
                                profile_id,
                                profile_name,
                                prompt,
                            })
                            .await;
                        let _ = prototype.update(cx, |prototype, cx| {
                            prototype.note_saved_password_written(
                                tab_id,
                                result,
                                &written_prompt,
                                cx,
                            );
                        });
                    })
                    .detach();
                }
                SavedPasswordPromptAction::FillThroughInput { data, .. } => {
                    // A saved password is never a broadcast keystroke.
                    if let Some(binding) = self.tab_binding_of(tab_id) {
                        let _ = binding.inject_input(
                            InjectionPayload::RawBytes(data.as_bytes()),
                            InjectionScope::LocalOnly,
                        );
                    }
                }
                SavedPasswordPromptAction::NotifyNotSent => {
                    self.notify_saved_password_not_sent(cx);
                }
            }
        }
    }

    /// Applies a saved-password source lookup to the tab that asked for it.
    fn resolve_password_prompt_source(
        &mut self,
        tab_id: usize,
        check_id: u64,
        result: Result<Option<SudoPasswordSource>, String>,
        cx: &mut Context<Self>,
    ) {
        let actions = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            tab.password_prompt.resolve_source(check_id, result)
        };
        if !actions.is_empty() {
            self.dispatch_password_prompt_actions(tab_id, actions, cx);
        }
    }

    /// Applies whether the backend wrote a saved password.
    fn note_saved_password_written(
        &mut self,
        tab_id: usize,
        result: Result<bool, String>,
        prompt: &str,
        cx: &mut Context<Self>,
    ) {
        let actions = {
            let Some(tab) = self.tabs.get_mut(tab_id) else {
                return;
            };
            tab.password_prompt
                .note_written(result, prompt, password_prompt_now_ms())
        };
        if !actions.is_empty() {
            self.dispatch_password_prompt_actions(tab_id, actions, cx);
        }
    }

    /// Shows the destructive toast that the saved password was not sent.
    fn notify_saved_password_not_sent(&mut self, cx: &mut Context<Self>) {
        let title = self.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_NOT_SENT_TITLE);
        let description =
            self.saved_password_text(cx, keys::connection::SUDO_AUTOFILL_NOT_SENT_DESCRIPTION);
        self.ui.toast_center.update(cx, |center, cx| {
            center.push(ToastVariant::Destructive, title, Some(description), cx);
        });
    }

    /// Re-reads Caps Lock and starts the spell-it-out notice at a prompt.
    ///
    /// The mark that replaces the key is easy to miss the first time, so the
    /// words show for a moment when Caps Lock turns on, or is already on as
    /// the prompt appears. Typing does not cut them short.
    pub(in crate::app::window) fn sync_caps_lock_notice(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let caps_lock = window.capslock().on;
        let now = Instant::now();
        let ids: Vec<usize> = self.tabs.ordered().map(|(id, _)| id).collect();
        let mut started = None;
        for id in ids {
            let Some(tab) = self.tabs.get_mut(id) else {
                continue;
            };
            if tab.password_prompt.note_caps_lock(caps_lock, now) {
                started = Some((id, tab.password_prompt.notice_generation()));
            }
        }
        if let Some((tab_id, generation)) = started {
            self.spawn_caps_lock_notice_expiry(tab_id, generation, cx);
            cx.notify();
        }
    }

    /// Ends a spelled-out notice when its timer elapses.
    fn spawn_caps_lock_notice_expiry(
        &self,
        tab_id: usize,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |prototype, cx| {
            cx.background_executor()
                .timer(controller::CAPS_LOCK_NOTICE)
                .await;
            let _ = prototype.update(cx, |prototype, cx| {
                let expired = prototype
                    .tabs
                    .get_mut(tab_id)
                    .is_some_and(|tab| tab.password_prompt.expire_notice(generation));
                if expired {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Re-reads Caps Lock when a modifier key changes, which turns it on.
    pub(in crate::app::window) fn password_prompt_modifiers_changed(
        &mut self,
        _event: &gpui_kit::ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_caps_lock_notice(window, cx);
    }

    /// The binding of the tab with `tab_id`, for the attention store.
    fn tab_binding_of(&self, tab_id: usize) -> Option<Rc<TabBinding>> {
        self.tabs.get(tab_id)?.binding.clone()
    }

    /// The backend of the tab with `tab_id`.
    fn password_prompt_backend(
        &self,
        tab_id: usize,
    ) -> Option<Arc<dyn controller::SudoPasswordBackend>> {
        Some(self.tabs.get(tab_id)?.password_prompt.backend())
    }

    /// Translates one saved-password label, falling back to its catalogue key.
    fn saved_password_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a saved-password label: {error}");
            key.as_str().to_string()
        })
    }

    /// Translates one saved-password label with interpolation arguments.
    fn saved_password_text_with(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.ui
            .locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a saved-password label: {error}");
                request.key.as_str().to_string()
            })
    }
}
