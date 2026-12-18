//! One tab's saved-password state and the backend it asks.
//!
//! Ported from `savedPasswordPrompts.ts` on top of the shared
//! `tterm_core::saved_password_prompts` rules. The controller keeps the model and
//! the timer-driven Caps Lock notice; every side effect is one
//! [`SavedPasswordPromptAction`] the window performs, so a test can drive the
//! whole prompt, lookup, fill and rejection sequence without a server.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use regress::Regex;
use tterm_core::config::AppConfig;
use tterm_core::saved_password_prompts::{
    FillRequest, PromptConnection, SavedPasswordPromptAction, SavedPasswordPromptState,
    SavedPasswordPrompts, SudoPasswordSource,
};
use tterm_core::services::AppServices;
use tterm_terminal::sudo_prompt::compile_prompt_patterns;

use crate::terminal_demo::injection::ObserverId;
use crate::terminal_demo::session::Session;

/// How long the words that Caps Lock is on stay beside the cursor.
///
/// `useCapsLockNotice.ts` keeps them up for the same time and does not cut
/// them short while the user types: the key that reveals Caps Lock is often
/// the first one typed, and with Caps Lock on the stars count a wrong
/// password.
pub(super) const CAPS_LOCK_NOTICE: Duration = Duration::from_millis(2500);

/// A future the backend trait hands back without naming a concrete type.
pub(crate) type BackendFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Which saved password answers a prompt, asked on a worker.
pub(crate) struct SourceLookup {
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
}

/// One saved-password write, asked on a worker.
pub(crate) struct SavedPasswordWrite {
    pub tab_id: String,
    pub session_nonce: u32,
    pub profile_id: Option<String>,
    pub profile_name: Option<String>,
    pub prompt: String,
}

/// The two answers a saved-password prompt needs from the backend.
///
/// The window uses [`LiveSudoPasswordBackend`]; tests replace it so the full
/// prompt, lookup, fill and rejection sequence runs without a real SSH server.
pub(crate) trait SudoPasswordBackend: Send + Sync + 'static {
    /// The saved password that would answer this prompt, or `None`.
    fn lookup_source(
        &self,
        request: SourceLookup,
    ) -> BackendFuture<Result<Option<SudoPasswordSource>, String>>;

    /// Writes the saved password while the prompt still waits.
    fn write_saved_password(
        &self,
        request: SavedPasswordWrite,
    ) -> BackendFuture<Result<bool, String>>;
}

/// The backend the window runs against the application's credential store.
pub(crate) struct LiveSudoPasswordBackend {
    services: Arc<AppServices>,
}

impl LiveSudoPasswordBackend {
    pub(crate) fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }
}

impl SudoPasswordBackend for LiveSudoPasswordBackend {
    fn lookup_source(
        &self,
        request: SourceLookup,
    ) -> BackendFuture<Result<Option<SudoPasswordSource>, String>> {
        let services = Arc::clone(&self.services);
        Box::pin(async move {
            // `get_sudo_password_source` uses `run_blocking`, which requires a
            // Tokio runtime context even when this future is polled on GPUI's
            // foreground executor.
            let runtime = services.shared.runtime.clone();
            let source = runtime
                .spawn(async move {
                    services
                        .get_sudo_password_source(request.profile_id, request.profile_name)
                        .await
                })
                .await
                .map_err(|error| format!("Failed to look up a saved sudo password: {error}"))??;
            Ok(source.map(|source| match source {
                tterm_core::core::session::SudoPasswordSource::Sudo => SudoPasswordSource::Sudo,
                tterm_core::core::session::SudoPasswordSource::Login => SudoPasswordSource::Login,
            }))
        })
    }

    fn write_saved_password(
        &self,
        request: SavedPasswordWrite,
    ) -> BackendFuture<Result<bool, String>> {
        let services = Arc::clone(&self.services);
        Box::pin(async move {
            // `write_saved_password_for_sudo` uses `run_blocking`, so it must
            // run on the app's Tokio runtime rather than GPUI's executor.
            let runtime = services.shared.runtime.clone();
            runtime
                .spawn(async move {
                    services
                        .write_saved_password_for_sudo(
                            request.tab_id,
                            request.session_nonce,
                            request.profile_id,
                            request.profile_name,
                            request.prompt,
                        )
                        .await
                })
                .await
                .map_err(|error| format!("Failed to write a saved sudo password: {error}"))?
        })
    }
}

/// One tab's saved-password offers, feedback and Caps Lock notice.
pub(crate) struct PasswordPromptController {
    prompts: SavedPasswordPrompts,
    backend: Arc<dyn SudoPasswordBackend>,
    patterns: Vec<Regex>,
    password_feedback: bool,
    /// The state the bar and the cursor overlay draw.
    shown: Option<SavedPasswordPromptState>,
    /// The session's line-feed count already forwarded to the rules.
    observed_line_feeds: u64,
    /// The session's line-feed count when the current prompt opened, so stale
    /// keystrokes queued before that line feed (such as the Enter that ran
    /// `sudo -i`) cannot dismiss a newly opened offer.
    prompt_opened_line_feeds: Option<u64>,
    caps_lock: bool,
    /// When the spelled-out notice stops; `None` while it is not up.
    notice_until: Option<Instant>,
    /// Which timer may end the notice, so an older one cannot end a newer.
    notice_generation: u64,
    /// Whether this prompt already spelled out that Caps Lock is on.
    notice_shown: bool,
    session: Option<Arc<Session>>,
    input_observer: Option<ObserverId>,
}

impl PasswordPromptController {
    /// Builds the state for one session generation.
    pub(super) fn new(
        tab_id: String,
        session_nonce: u32,
        connection: PromptConnection,
        backend: Arc<dyn SudoPasswordBackend>,
        config: &AppConfig,
    ) -> Self {
        let patterns = compile_prompt_patterns(&config.sudo_prompt_patterns);
        Self {
            prompts: SavedPasswordPrompts::new(
                tab_id,
                i64::from(session_nonce),
                Some(connection),
                false,
            ),
            backend,
            patterns,
            password_feedback: config.password_feedback,
            shown: None,
            observed_line_feeds: 0,
            prompt_opened_line_feeds: None,
            caps_lock: false,
            notice_until: None,
            notice_generation: 0,
            notice_shown: false,
            session: None,
            input_observer: None,
        }
    }

    /// The state the window draws, if a prompt waits.
    pub(super) fn shown(&self) -> Option<&SavedPasswordPromptState> {
        self.shown.as_ref()
    }

    /// Whether any prompt state is being drawn.
    pub(in crate::terminal_demo::window) fn has_prompt(&self) -> bool {
        self.shown.is_some()
    }

    /// How many stars the cursor overlay shows, or `None` when they are off.
    ///
    /// Remote output that echoes its own mask (such as Ubuntu's `pwfeedback`)
    /// already draws the stars, so returning `None` there keeps the key icon
    /// and Caps Lock warning beside the cursor without duplicate stars.
    pub(super) fn typed_marks(&self) -> Option<usize> {
        if !self.password_feedback {
            return None;
        }
        match self.shown.as_ref() {
            Some(SavedPasswordPromptState::Manual {
                remote_masked: true,
                ..
            }) => None,
            Some(SavedPasswordPromptState::Manual { typed, .. }) => {
                Some(usize::try_from(*typed).unwrap_or(0))
            }
            _ => Some(0),
        }
    }

    /// Whether Caps Lock was on when the window last checked.
    pub(super) fn caps_lock(&self) -> bool {
        self.caps_lock
    }

    /// Whether the words that Caps Lock is on are still up.
    pub(super) fn notice_active(&self, now: Instant) -> bool {
        self.notice_until.is_some_and(|until| now < until)
    }

    /// Whether the session waits at a password prompt.
    ///
    /// The predicted echo reads it too, because a prompt that masks its input
    /// would draw the typed keys where the password is.
    pub(crate) fn is_at_password_prompt(&self) -> bool {
        self.prompts.is_at_password_prompt()
    }

    /// Checks the line under the cursor after output was parsed.
    #[cfg(test)]
    pub(super) fn check_line(
        &mut self,
        line_feeds: u64,
        line: &str,
        now_ms: u64,
    ) -> Vec<SavedPasswordPromptAction> {
        self.check_line_with_context(line_feeds, line, &[], now_ms)
    }

    /// Checks the line under the cursor together with the non-empty lines
    /// immediately above it (nearest first).
    pub(super) fn check_line_with_context(
        &mut self,
        line_feeds: u64,
        line: &str,
        preceding_lines: &[String],
        now_ms: u64,
    ) -> Vec<SavedPasswordPromptAction> {
        let previous_key = self.prompts.current_prompt_key().map(str::to_owned);
        // The rules key a prompt by their feed count, which only has to differ
        // between two prompts; one step per check keeps a large output batch
        // from walking its whole newline total.
        if line_feeds != self.observed_line_feeds {
            self.prompts.note_line_feed();
        }
        self.observed_line_feeds = line_feeds;
        let actions = self.prompts.check_password_prompt_with_context(
            line,
            preceding_lines,
            &self.patterns,
            now_ms,
        );
        let next_key = self.prompts.current_prompt_key();
        if next_key.is_none() {
            self.prompt_opened_line_feeds = None;
        } else if previous_key.as_deref() != next_key {
            self.prompt_opened_line_feeds = Some(line_feeds);
        }
        self.apply(actions)
    }

    /// Applies a saved-password source lookup result.
    pub(super) fn resolve_source(
        &mut self,
        check_id: u64,
        result: Result<Option<SudoPasswordSource>, String>,
    ) -> Vec<SavedPasswordPromptAction> {
        let actions = match result {
            Ok(source) => self.prompts.resolve_saved_password_source(check_id, source),
            Err(error) => {
                eprintln!("tterm-gpui: failed to look up a saved sudo password: {error}");
                self.prompts.fail_saved_password_source(check_id)
            }
        };
        self.apply(actions)
    }

    /// Applies whether the backend wrote the saved password.
    pub(super) fn note_written(
        &mut self,
        result: Result<bool, String>,
        prompt: &str,
        now_ms: u64,
    ) -> Vec<SavedPasswordPromptAction> {
        let written = match result {
            Ok(written) => written,
            Err(error) => {
                eprintln!("tterm-gpui: failed to write a saved sudo password: {error}");
                false
            }
        };
        let actions = self.prompts.note_password_written(written, now_ms, prompt);
        self.apply(actions)
    }

    /// Types `data` at the prompt and counts the hidden characters.
    pub(super) fn type_at_prompt(&mut self, data: &str) -> Vec<SavedPasswordPromptAction> {
        let actions = self.prompts.type_at_prompt(data);
        self.apply(actions)
    }

    /// Types `data` observed at `input_line_feeds`, ignoring keystrokes that
    /// were sent before the line feed that opened the current prompt.
    pub(super) fn type_at_prompt_at(
        &mut self,
        data: &str,
        input_line_feeds: Option<u64>,
    ) -> Vec<SavedPasswordPromptAction> {
        if let (Some(input_lf), Some(prompt_lf)) = (input_line_feeds, self.prompt_opened_line_feeds)
            && input_lf < prompt_lf
        {
            return Vec::new();
        }
        self.type_at_prompt(data)
    }

    /// Sends the offered saved password.
    pub(super) fn fill(&mut self) -> FillRequest {
        let FillRequest {
            filled,
            prompt,
            actions,
        } = self.prompts.fill();
        let actions = self.apply(actions);
        FillRequest {
            filled,
            prompt,
            actions,
        }
    }

    /// Closes the offer and leaves the user to type.
    pub(super) fn dismiss(&mut self) -> Vec<SavedPasswordPromptAction> {
        let actions = self.prompts.dismiss();
        self.apply(actions)
    }

    /// Applies accepted Connection settings without restarting the session.
    pub(crate) fn set_connection_settings(
        &mut self,
        password_feedback: bool,
        patterns: Vec<Regex>,
    ) {
        self.password_feedback = password_feedback;
        self.patterns = patterns;
    }

    /// Records Caps Lock and starts the notice when the prompt needs it.
    ///
    /// The notice starts when Caps Lock turns on, or is already on as the
    /// prompt opens. Returns whether it started, so the window spawns the one
    /// timer that ends it. Turning Caps Lock off ends a notice that is still
    /// up and lets the next prompt spell it out again.
    pub(super) fn note_caps_lock(&mut self, caps_lock: bool, now: Instant) -> bool {
        let was_on = self.caps_lock;
        self.caps_lock = caps_lock;
        if !caps_lock {
            if was_on {
                self.notice_shown = false;
                self.notice_until = None;
                self.notice_generation += 1;
            }
            return false;
        }
        if self.notice_shown || !self.has_prompt() {
            return false;
        }
        self.notice_shown = true;
        self.notice_generation += 1;
        self.notice_until = Some(now + CAPS_LOCK_NOTICE);
        true
    }

    /// The timer generation that may end the current notice.
    pub(super) fn notice_generation(&self) -> u64 {
        self.notice_generation
    }

    /// Ends the notice if `generation` is still the one it started under.
    pub(super) fn expire_notice(&mut self, generation: u64) -> bool {
        if generation != self.notice_generation || self.notice_until.is_none() {
            return false;
        }
        self.notice_until = None;
        true
    }

    /// Takes over the input observer a session already holds.
    pub(super) fn set_input_observer(&mut self, session: Arc<Session>, id: ObserverId) {
        self.session = Some(session);
        self.input_observer = Some(id);
    }

    /// The backend this tab asks.
    pub(super) fn backend(&self) -> Arc<dyn SudoPasswordBackend> {
        Arc::clone(&self.backend)
    }

    /// Mirrors the state a batch of actions leaves behind.
    ///
    /// Only the batch's final state counts: a typed character clears the offer
    /// and opens a manual prompt in one batch, and the Caps Lock notice must
    /// survive that the way it survives typing in the reference.
    fn apply(&mut self, actions: Vec<SavedPasswordPromptAction>) -> Vec<SavedPasswordPromptAction> {
        for action in &actions {
            if let SavedPasswordPromptAction::Show(state) = action {
                self.shown = state.clone();
            }
        }
        if self.shown.is_none() {
            self.notice_shown = false;
            self.notice_until = None;
        }
        actions
    }
}

impl Drop for PasswordPromptController {
    fn drop(&mut self) {
        if let (Some(session), Some(id)) = (&self.session, self.input_observer.take()) {
            session.remove_input_observer(id);
        }
    }
}
