//! The master-password prompt for locked saved passwords.
//!
//! The window owns one dialog entity for its whole life, so the startup prompt
//! and a prompt opened on behalf of an action share the same field, the same
//! inline error and the same place the keyboard returns to. The work itself
//! goes through [`StartupVault`]: the running application answers it from the
//! shared secret store, and a test answers it with a spy, so the prompt never
//! needs a real vault to be exercised.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable as _, KeyDownEvent,
    WeakEntity, Window,
};
use tterm_core::core::blocking::run_blocking;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::ssh::secret_store::types::{SecretBackendStatus, SecretStoreState};
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;
use crate::settings::security::actions;

use self::state::{StartupUnlockEvent, StartupUnlockVariant};

pub mod state;
#[cfg(test)]
mod tests;
mod view;

/// The dialog's scrim, its card and the controls a test looks up.
pub(crate) const OVERLAY_ID: &str = "startup-unlock-overlay";
pub(crate) const DIALOG_ID: &str = "startup-unlock-dialog";
pub(crate) const TRAP_ID: &str = "startup-unlock-focus-trap";
pub(crate) const TITLE_ID: &str = "startup-unlock-title";
pub(crate) const DESCRIPTION_ID: &str = "startup-unlock-description";
pub(crate) const PASSWORD_ID: &str = "startup-unlock-password";
pub(crate) const PASSWORD_LABEL_ID: &str = "startup-unlock-password-label";
pub(crate) const ERROR_ID: &str = "startup-unlock-error";
pub(crate) const CANCEL_ID: &str = "startup-unlock-cancel";
pub(crate) const SUBMIT_ID: &str = "startup-unlock-submit";
pub(crate) const SPINNER_ID: &str = "startup-unlock-spinner";

/// One asynchronous vault call.
pub type StartupVaultFuture =
    Pin<Box<dyn Future<Output = Result<SecretBackendStatus, String>> + Send + 'static>>;

/// The vault work the prompt asks for: the status that decides whether it
/// opens, and the unlock it submits.
pub trait StartupVault: Send + Sync + 'static {
    /// Reads the vault status; the caller runs this off the UI thread.
    fn status(&self) -> StartupVaultFuture;

    /// Unlocks saved passwords with `password`, finishing a migration or
    /// restoring the credential store key when that is what the mode needs.
    fn unlock(&self, password: String) -> StartupVaultFuture;
}

/// The vault the running application talks to.
pub struct ProductionVault {
    runtime: tokio::runtime::Handle,
    secrets: SecretStoreState,
    data_dir: PathBuf,
}

impl ProductionVault {
    /// Reaches the secret store and its data directory through the shared
    /// services.
    pub fn new(services: &Arc<AppServices>) -> Self {
        Self {
            runtime: services.shared.runtime.clone(),
            secrets: services.shared.secrets.clone(),
            data_dir: services.shared.paths.data_dir.clone(),
        }
    }
}

impl StartupVault for ProductionVault {
    fn status(&self) -> StartupVaultFuture {
        let runtime = self.runtime.clone();
        let secrets = self.secrets.clone();
        // The prompt awaits this on GPUI's executor, which enters no Tokio
        // reactor, so the blocking call has to be spawned onto the shared
        // runtime instead of being polled where the dialog runs.
        Box::pin(async move {
            runtime
                .spawn(async move { run_blocking(move || secrets.get_status()).await })
                .await
                .map_err(|error| error.to_string())?
        })
    }

    fn unlock(&self, password: String) -> StartupVaultFuture {
        let runtime = self.runtime.clone();
        let secrets = self.secrets.clone();
        let data_dir = self.data_dir.clone();
        Box::pin(async move {
            runtime
                .spawn(async move { actions::unlock_vault(secrets, data_dir, password).await })
                .await
                .map_err(|error| error.to_string())?
        })
    }
}

/// The prompt that asks for the password of locked saved passwords.
pub struct StartupUnlockDialog {
    open: bool,
    theme: Theme,
    locale: Locale,
    variant: StartupUnlockVariant,
    /// The status the prompt explains; `None` while it has never opened.
    status: Option<SecretBackendStatus>,
    /// The masked field, created with the window it is first shown in.
    input: Option<Entity<InputState>>,
    busy: bool,
    /// Why the last unlock failed, shown inside the card.
    error: Option<String>,
    focus: FocusHandle,
    cancel_focus: FocusHandle,
    submit_focus: FocusHandle,
    /// The focus the window had before the dialog opened, so closing it gives
    /// the keyboard back to whatever had it.
    return_focus: Option<FocusHandle>,
    vault: Arc<dyn StartupVault>,
    /// Counts openings, so a result that belongs to an earlier one is dropped.
    generation: u64,
    /// The entity, so a click handler built without a context can reach it.
    this: WeakEntity<Self>,
}

impl EventEmitter<StartupUnlockEvent> for StartupUnlockDialog {}

impl StartupUnlockDialog {
    /// Creates the dialog over the vault it unlocks, ready to be opened.
    pub fn new(
        theme: Theme,
        locale: Locale,
        vault: Arc<dyn StartupVault>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            open: false,
            theme,
            locale,
            variant: StartupUnlockVariant::Startup,
            status: None,
            input: None,
            busy: false,
            error: None,
            focus: cx.focus_handle().tab_stop(false),
            cancel_focus: cx.focus_handle().tab_stop(true),
            submit_focus: cx.focus_handle().tab_stop(true),
            return_focus: None,
            vault,
            generation: 0,
            this: cx.entity().downgrade(),
        }
    }

    /// Shows the prompt for `status` and takes the keyboard.
    ///
    /// The field is created on the first open and reused afterwards; every
    /// open starts empty, so a password typed at an earlier prompt cannot be
    /// resubmitted by accident.
    pub fn open(
        &mut self,
        status: SecretBackendStatus,
        variant: StartupUnlockVariant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.status = Some(status);
        self.variant = variant;
        self.busy = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        self.return_focus = window.focused(cx);
        let placeholder = self.text(keys::security::MASTER_PASSWORD_PLACEHOLDER);
        let input = self.masked_input(window, cx);
        input.update(cx, |input, cx| {
            input.set_value(String::new(), window, cx);
            input.set_placeholder(placeholder, window, cx);
            input.focus(window, cx);
        });
        self.open = true;
        cx.notify();
    }

    /// Hides the prompt, gives the keyboard back and reports the dismissal.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.hide(window, cx);
        cx.emit(StartupUnlockEvent::Dismissed);
    }

    /// Whether the prompt is on screen.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Replaces the palette the prompt paints with.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Replaces the language the prompt renders in.
    pub fn set_locale(&mut self, locale: Locale, cx: &mut Context<Self>) {
        if self.locale.language() == locale.language() {
            return;
        }
        self.locale = locale;
        cx.notify();
    }

    /// The prompt's overlay, or nothing while it is closed.
    pub fn element(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        Some(view::render(self, window, cx))
    }

    /// Handles one key while the prompt is open.
    ///
    /// Every key is consumed so nothing behind the prompt reacts to it, but
    /// only the dialog's own keys are stopped here: an ordinary typing key
    /// still reaches the focused password field. Returns whether the key was
    /// consumed, which is false only while the dialog is closed.
    pub fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open {
            return false;
        }
        if self.busy {
            // The running write owns the dialog: Escape must not abandon it
            // and a second submit must not start another.
            if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                window.prevent_default();
                cx.stop_propagation();
            }
            return true;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit(window, cx);
            }
            "tab" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cycle_focus(event.keystroke.modifiers.shift, window, cx);
            }
            "space" if self.cancel_focus.is_focused(window) => {
                window.prevent_default();
                cx.stop_propagation();
                self.close(window, cx);
            }
            "space" if self.submit_focus.is_focused(window) => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit(window, cx);
            }
            _ => {}
        }
        true
    }

    /// The masked password field, created with the window it is first shown in.
    fn masked_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        match self.input.clone() {
            Some(input) => input,
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).masked(true));
                self.input = Some(input.clone());
                input
            }
        }
    }

    /// What the field holds right now, which decides whether Submit is live.
    fn typed_password(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// Whether the password was set while the old vault was still pending,
    /// which makes the unlock a migration.
    fn is_migrating(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|status| status.migration_pending)
    }

    /// Sends the typed password to the vault, off the UI thread.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.busy {
            return;
        }
        let password = self.typed_password(cx);
        if password.is_empty() {
            return;
        }
        let migrated = self.is_migrating();
        let vault = Arc::clone(&self.vault);
        let generation = self.generation;
        self.busy = true;
        self.error = None;
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |dialog, cx| {
            let result = vault.unlock(password).await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = dialog.update(cx, |dialog, cx| {
                    dialog.apply_unlock(result, migrated, generation, window, cx);
                });
            });
        })
        .detach();
    }

    /// Applies a finished unlock, dropping one that belongs to an earlier
    /// opening of the dialog.
    fn apply_unlock(
        &mut self,
        result: Result<SecretBackendStatus, String>,
        migrated: bool,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if generation != self.generation || !self.open {
            return;
        }
        self.busy = false;
        match result {
            Ok(_status) => {
                self.hide(window, cx);
                cx.emit(StartupUnlockEvent::Unlocked { migrated });
            }
            Err(error) => {
                // The prompt stays open so the password can be retried, and
                // the reason is visible inside the card.
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    /// Hides the prompt without reporting anything, which the unlock path
    /// uses before it reports what happened.
    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.busy = false;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        self.clear_password(window, cx);
        if let Some(focus) = self.return_focus.take() {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Empties the field, so a submitted or abandoned password never stays in
    /// memory.
    fn clear_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.input.clone() else {
            return;
        };
        input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
    }

    /// Moves through the field and then Cancel and Submit, wrapping at the
    /// ends so Tab never leaves the card.
    fn cycle_focus(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut controls = Vec::with_capacity(3);
        if let Some(input) = self.input.clone() {
            controls.push(input.read(cx).focus_handle(cx));
        }
        controls.push(self.cancel_focus.clone());
        controls.push(self.submit_focus.clone());
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    /// One catalogue label in the prompt's language.
    fn text(&self, key: TranslationKey) -> String {
        self.locale.text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a startup unlock label: {error}");
            key.as_str().to_string()
        })
    }

    /// Replaces the vault the prompt talks to, so a test can answer it.
    #[cfg(test)]
    pub(crate) fn set_vault(&mut self, vault: Arc<dyn StartupVault>, cx: &mut Context<Self>) {
        self.vault = vault;
        cx.notify();
    }

    /// The field's text, for the tests that prove it is emptied.
    #[cfg(test)]
    pub(crate) fn password(&self, cx: &App) -> String {
        self.typed_password(cx)
    }

    /// Why the last unlock failed, once it did.
    #[cfg(test)]
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether an unlock is running.
    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy
    }
}
