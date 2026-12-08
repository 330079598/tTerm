//! Headless tests for the startup unlock prompt.
//!
//! Each case renders the real dialog in a test window over a spy vault, so the
//! password a submit sends and the event it emits are both observable. The
//! rule that decides whether the prompt appears at all is tested directly.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, Context, Entity, KeyDownEvent, Render, Subscription, TestAppContext, VisualTestContext,
    Window, div,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::ssh::secret_store::types::{SecretBackendStatus, SecretStoreState};
use tterm_ui::tokens::palette::DARK;

use super::state::{StartupUnlockEvent, StartupUnlockVariant, should_prompt_startup_vault_unlock};
use super::{
    CANCEL_ID, DIALOG_ID, ERROR_ID, ProductionVault, SUBMIT_ID, StartupUnlockDialog, StartupVault,
    StartupVaultFuture,
};
use crate::locale::Locale;
use crate::terminal_demo::runtime::test_runtime_with_secrets;

/// A backend status a test asks the prompt about.
fn status(
    storage_mode: &str,
    unlocked: bool,
    has_master_password: bool,
    migration_pending: bool,
) -> SecretBackendStatus {
    SecretBackendStatus {
        storage_mode: storage_mode.to_string(),
        keyring_available: true,
        unlocked,
        has_master_password,
        persistence_available: unlocked,
        migration_pending,
        verification_method: "none".to_string(),
        message: None,
    }
}

/// The status of a locked vault in password mode with a master password.
fn locked_password_vault() -> SecretBackendStatus {
    status("password", false, true, false)
}

/// A vault that records every password it is asked to unlock and answers with
/// the result it was built with, or never answers at all.
#[derive(Default)]
struct SpyVault {
    passwords: Mutex<Vec<String>>,
    answer: Mutex<Option<Result<SecretBackendStatus, String>>>,
    pending: bool,
}

impl SpyVault {
    fn accepting() -> Self {
        Self {
            answer: Mutex::new(Some(Ok(status("password", true, true, false)))),
            ..Self::default()
        }
    }

    fn failing(message: &str) -> Self {
        Self {
            answer: Mutex::new(Some(Err(message.to_string()))),
            ..Self::default()
        }
    }

    fn pending() -> Self {
        Self {
            pending: true,
            ..Self::default()
        }
    }

    fn passwords(&self) -> Vec<String> {
        self.passwords
            .lock()
            .map(|passwords| passwords.clone())
            .unwrap_or_default()
    }
}

impl StartupVault for SpyVault {
    fn status(&self) -> StartupVaultFuture {
        Box::pin(async { Ok(locked_password_vault()) })
    }

    fn unlock(&self, password: String) -> StartupVaultFuture {
        if let Ok(mut passwords) = self.passwords.lock() {
            passwords.push(password);
        }
        if self.pending {
            return Box::pin(std::future::pending());
        }
        let answer = self
            .answer
            .lock()
            .ok()
            .and_then(|mut answer| answer.take())
            .unwrap_or_else(|| Err("the test vault had no answer left".to_string()));
        Box::pin(async move { answer })
    }
}

/// Collects every event the dialog emits into a list the test reads.
struct Recorder {
    _subscription: Subscription,
}

impl Recorder {
    fn new(
        dialog: &Entity<StartupUnlockDialog>,
        events: &Arc<Mutex<Vec<StartupUnlockEvent>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = Arc::clone(events);
        let subscription = cx.subscribe(dialog, move |_, _, event: &StartupUnlockEvent, _| {
            if let Ok(mut events) = events.lock() {
                events.push(event.clone());
            }
        });
        Self {
            _subscription: subscription,
        }
    }
}

impl Render for Recorder {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The test window: the dialog above the surface it covers, with the key
/// routing the window root performs in production.
struct Probe {
    dialog: Entity<StartupUnlockDialog>,
}

impl Probe {
    fn new(dialog: Entity<StartupUnlockDialog>, cx: &mut Context<Self>) -> Self {
        cx.observe(&dialog, |_, _, cx| cx.notify()).detach();
        Self { dialog }
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.dialog.read(cx).element(window, cx);
        div()
            .relative()
            .size_full()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.dialog.update(cx, |dialog, cx| {
                    dialog.handle_key_down(event, window, cx);
                });
            }))
            .children(overlay)
    }
}

/// The dialog, its recorder, and the window that draws both.
struct Harness<'a> {
    dialog: Entity<StartupUnlockDialog>,
    events: Arc<Mutex<Vec<StartupUnlockEvent>>>,
    _recorder: Entity<Recorder>,
    visual: &'a mut VisualTestContext,
}

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, vault: Arc<SpyVault>) -> Self {
        cx.update(gpui_kit::init);
        let vault: Arc<dyn StartupVault> = vault;
        let dialog =
            cx.new(|cx| StartupUnlockDialog::new(DARK, Locale::new(Language::En), vault, cx));
        let events = Arc::new(Mutex::new(Vec::new()));
        let recorder = cx.new(|cx| Recorder::new(&dialog, &events, cx));
        let (_, visual) = cx.add_window_view(|_, cx| Probe::new(dialog.clone(), cx));
        Self {
            dialog,
            events,
            _recorder: recorder,
            visual,
        }
    }

    fn open(&mut self, status: SecretBackendStatus, variant: StartupUnlockVariant) {
        let dialog = self.dialog.clone();
        self.visual.update(move |window, cx| {
            dialog.update(cx, |dialog, cx| dialog.open(status, variant, window, cx));
            window.render_frame(cx);
        });
    }

    fn redraw(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, id: &str) {
        let id = id.to_string();
        self.visual.update(move |window, cx| window.click(id, cx));
    }

    fn events(&self) -> Vec<StartupUnlockEvent> {
        self.events
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }
}

/// The catalogue text of one key, in the English catalogue the dialog starts
/// in.
fn english(key: TranslationKey) -> String {
    Locale::new(Language::En)
        .text(key)
        .expect("the English catalogue holds every security key")
}

fn wait_until(visual: &mut VisualTestContext, mut condition: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if visual.update(|_, cx| condition(cx)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the prompt to answer"
        );
        visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_prompt_appears_only_when_a_password_can_open_saved_passwords() {
    let unlocked = status("system", true, true, false);
    assert!(!should_prompt_startup_vault_unlock(&unlocked, false, false));

    let system = status("system", false, true, false);
    assert!(should_prompt_startup_vault_unlock(&system, false, false));
    assert!(!should_prompt_startup_vault_unlock(&system, false, true));

    let password = status("password", false, true, false);
    assert!(should_prompt_startup_vault_unlock(&password, true, false));
    assert!(!should_prompt_startup_vault_unlock(&password, false, false));

    let memory = status("memory", false, true, false);
    assert!(!should_prompt_startup_vault_unlock(&memory, true, false));

    let migration = status("memory", false, false, true);
    assert!(should_prompt_startup_vault_unlock(&migration, false, false));

    let no_master_password = status("system", false, false, false);
    assert!(!should_prompt_startup_vault_unlock(
        &no_master_password,
        false,
        false
    ));
}

#[gpui_kit::test]
fn every_variant_and_mode_shows_its_own_labels(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));

    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    harness.visual.update(|window, _| {
        assert!(
            window
                .find_by_label(&english(keys::security::STARTUP_UNLOCK_TITLE))
                .visible()
        );
        assert!(
            window
                .find_by_label(&english(keys::security::STARTUP_UNLOCK_DESCRIPTION))
                .visible()
        );
        assert!(
            window
                .find_by_label(&english(keys::security::SKIP_STARTUP_UNLOCK))
                .visible()
        );
        assert!(
            window
                .find_by_label(&english(keys::security::UNLOCK))
                .visible()
        );
    });

    harness.open(locked_password_vault(), StartupUnlockVariant::Action);
    harness.visual.update(|window, _| {
        assert!(
            window
                .find_by_label(&english(keys::security::UNLOCK_DESCRIPTION))
                .visible(),
            "an action prompt explains the action it unlocks"
        );
        assert!(
            window
                .find_by_label(&english(keys::COMMON_CANCEL))
                .visible()
        );
    });

    harness.open(
        status("system", false, true, false),
        StartupUnlockVariant::Startup,
    );
    harness.visual.update(|window, _| {
        assert!(
            window
                .find_by_label(&english(keys::security::STARTUP_RECOVERY_DESCRIPTION))
                .visible(),
            "a lost credential store key asks for the recovery password"
        );
    });

    harness.open(
        status("system", false, true, true),
        StartupUnlockVariant::Startup,
    );
    harness.visual.update(|window, _| {
        assert!(
            window
                .find_by_label(&english(keys::security::MIGRATION_DESCRIPTION))
                .visible()
        );
        assert!(
            window
                .find_by_label(&english(keys::security::MIGRATE))
                .visible(),
            "a pending migration is finished with the old password"
        );
    });
}

#[gpui_kit::test]
fn an_empty_password_cannot_be_submitted(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    let dialog = harness.dialog.clone();

    harness.visual.simulate_keystrokes("enter");
    harness.redraw();

    assert!(vault.passwords().is_empty(), "nothing was sent");
    harness.visual.update(|_, cx| {
        assert!(dialog.read(cx).is_open(), "the prompt stays open");
    });
}

#[gpui_kit::test]
fn a_wrong_password_shows_its_reason_and_keeps_the_prompt_open(cx: &mut TestAppContext) {
    let message = "That master password is not correct.";
    let vault = Arc::new(SpyVault::failing(message));
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    let dialog = harness.dialog.clone();

    harness.visual.simulate_input("wrong");
    harness.visual.simulate_keystrokes("enter");
    wait_until(harness.visual, |cx| dialog.read(cx).error().is_some());
    harness.redraw();

    assert_eq!(vault.passwords(), vec!["wrong".to_string()]);
    harness.visual.update(|window, cx| {
        assert_eq!(dialog.read(cx).error(), Some(message));
        assert!(window.find(ERROR_ID).visible(), "the reason is visible");
        assert!(window.find(DIALOG_ID).visible(), "the prompt stays open");
        assert!(dialog.read(cx).is_open());
        assert!(!dialog.read(cx).is_busy(), "a failed attempt is not busy");
    });
    assert!(harness.events().is_empty(), "a failure reports no event");
}

#[gpui_kit::test]
fn a_valid_password_empties_the_field_reports_the_unlock_and_closes(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    let dialog = harness.dialog.clone();

    harness.visual.simulate_input("hunter2");
    harness.visual.simulate_keystrokes("enter");
    wait_until(harness.visual, |cx| !dialog.read(cx).is_open());

    assert_eq!(vault.passwords(), vec!["hunter2".to_string()]);
    harness.visual.update(|_, cx| {
        assert_eq!(dialog.read(cx).password(cx), "");
        assert!(!dialog.read(cx).is_busy());
    });
    assert_eq!(
        harness.events(),
        vec![StartupUnlockEvent::Unlocked { migrated: false }]
    );
}

#[gpui_kit::test]
fn finishing_a_migration_reports_that_it_migrated(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(
        status("system", false, true, true),
        StartupUnlockVariant::Startup,
    );
    let dialog = harness.dialog.clone();

    harness.visual.simulate_input("old-vault-password");
    harness.visual.simulate_keystrokes("enter");
    wait_until(harness.visual, |cx| !dialog.read(cx).is_open());

    assert_eq!(
        harness.events(),
        vec![StartupUnlockEvent::Unlocked { migrated: true }]
    );
}

#[gpui_kit::test]
fn skip_and_escape_dismiss_the_prompt(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    let dialog = harness.dialog.clone();

    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    harness.click(CANCEL_ID);
    harness.redraw();
    harness.visual.update(|_, cx| {
        assert!(!dialog.read(cx).is_open(), "Skip closes the prompt");
    });

    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    harness.visual.simulate_keystrokes("escape");
    harness.redraw();
    harness.visual.update(|_, cx| {
        assert!(!dialog.read(cx).is_open(), "Escape closes the prompt");
    });

    assert_eq!(
        harness.events(),
        vec![StartupUnlockEvent::Dismissed, StartupUnlockEvent::Dismissed]
    );
    assert!(vault.passwords().is_empty(), "no password was sent");
}

#[gpui_kit::test]
fn escape_and_skip_are_ignored_while_an_unlock_runs(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::pending());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(locked_password_vault(), StartupUnlockVariant::Startup);
    let dialog = harness.dialog.clone();

    harness.visual.simulate_input("hunter2");
    harness.visual.simulate_keystrokes("enter");
    harness.visual.run_until_parked();
    harness.visual.update(|_, cx| {
        assert!(dialog.read(cx).is_busy(), "the unlock is running");
    });

    harness.visual.simulate_keystrokes("escape");
    harness.click(CANCEL_ID);
    harness.redraw();

    harness.visual.update(|_, cx| {
        assert!(
            dialog.read(cx).is_open(),
            "a running unlock owns the prompt"
        );
        assert!(dialog.read(cx).is_busy());
    });
    assert_eq!(vault.passwords(), vec!["hunter2".to_string()]);
    assert!(harness.events().is_empty());
}

#[gpui_kit::test]
fn the_submit_button_sends_the_typed_password(cx: &mut TestAppContext) {
    let vault = Arc::new(SpyVault::accepting());
    let mut harness = Harness::new(cx, Arc::clone(&vault));
    harness.open(locked_password_vault(), StartupUnlockVariant::Action);
    let dialog = harness.dialog.clone();

    harness.visual.simulate_input("typed");
    harness.redraw();
    harness.click(SUBMIT_ID);
    wait_until(harness.visual, |cx| !dialog.read(cx).is_open());

    assert_eq!(vault.passwords(), vec!["typed".to_string()]);
}

/// The production vault runs its blocking status read on the shared Tokio
/// runtime rather than on the GPUI executor that awaits it.
#[gpui_kit::test]
fn the_production_vault_reads_its_status_on_the_tokio_runtime(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let runtime = test_runtime_with_secrets(SecretStoreState::with_keyring_available(false));
    let vault = ProductionVault::new(&runtime.services);
    let answer = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&answer);
    cx.spawn(async move |_| {
        let status = vault.status().await;
        if let Ok(mut answer) = slot.lock() {
            *answer = Some(status);
        }
    })
    .detach();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = answer.lock().ok().and_then(|mut answer| answer.take()) {
            // Reaching this point is the regression check: before the runtime
            // handle was used, spawning the blocking read from the GPUI
            // executor panicked because no Tokio reactor was entered.
            if let Err(error) = status {
                assert!(
                    !error.to_lowercase().contains("panicked"),
                    "the status task panicked instead of reporting a status: {error}"
                );
            }
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the production vault's status"
        );
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}
