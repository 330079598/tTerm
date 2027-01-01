//! Startup vault unlock: the prompt, the restored SSH tabs it holds and the
//! auto tunnels that wait with them.
//!
//! A restored SSH tab opens only once saved passwords are unlocked or the user
//! skips the prompt, so nothing connects while the vault is locked. Local
//! shells may start before the vault resolves. A waiting tab
//! keeps its place in the strip, so activating it replaces it in place and the
//! saved tab order, the active tab and every split stay exactly as restored.

use std::sync::{Arc, Mutex};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, KeyDownEvent, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::ssh::secret_store::types::SecretBackendStatus;
use tterm_terminal::terminal::{Config, Terminal};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use super::super::super::command::TabLaunch;
use super::super::session::predictive_echo;
use super::super::{INITIAL_CELL, INITIAL_GRID, Prototype, TabFactory, WindowTab};
use super::failed_tab;
use crate::app::window::connections::password_prompt;
use crate::app::window::connections::tunnel_page::actions;
use crate::app::window::tabs::picker;
use crate::app::window::tabs::tab_icons_sync;
use crate::app::window::tabs::tab_titles;
use crate::locale::Locale;
use crate::startup_unlock::ProductionVault;
use crate::startup_unlock::state::{
    StartupUnlockEvent, StartupUnlockVariant, should_prompt_startup_vault_unlock,
};
use crate::startup_unlock::{StartupUnlockDialog, StartupVault};

/// Starts the auto tunnels once the workspace may connect.
pub(in crate::app::window) type TunnelStarter = Arc<dyn Fn(&mut Context<Prototype>) + 'static>;

/// The startup gate: the prompt, the tabs it holds and the tunnels it delays.
pub(in crate::app::window) struct StartupUnlockState {
    /// The prompt, created with the window and kept for its whole life.
    pub(in crate::app::window) dialog: Entity<StartupUnlockDialog>,
    /// The vault the status check asks, shared with the prompt.
    pub(in crate::app::window) vault: Arc<dyn StartupVault>,
    /// The restored SSH tabs, keyed by internal tab id, with the launch that
    /// opens each once the gate resolves.
    pub(in crate::app::window) deferred_ssh: Vec<(usize, TabLaunch)>,
    /// Whether the user dismissed the startup prompt.
    pub(in crate::app::window) dismissed: bool,
    /// Whether the startup check answered, so it never answers twice.
    pub(in crate::app::window) resolved: bool,
    /// Whether the auto tunnels were already asked to start.
    pub(in crate::app::window) tunnels_started: bool,
    /// How the tunnels are started; a test replaces it with a counter.
    pub(in crate::app::window) start_tunnels: TunnelStarter,
    /// The prompt's events, subscribed once the window exists.
    pub(in crate::app::window) events: Option<Subscription>,
}

impl StartupUnlockState {
    /// Builds the gate over the shared services, holding no tabs yet.
    pub(in crate::app::window) fn new(
        theme: Theme,
        locale: &Entity<Locale>,
        services: &Arc<AppServices>,
        cx: &mut Context<Prototype>,
    ) -> Self {
        let vault: Arc<dyn StartupVault> = Arc::new(ProductionVault::new(services));
        let language = locale.read(cx).language();
        let dialog = cx.new(|cx| {
            StartupUnlockDialog::new(theme, Locale::new(language), Arc::clone(&vault), cx)
        });
        Self {
            dialog,
            vault,
            deferred_ssh: Vec::new(),
            dismissed: false,
            resolved: false,
            tunnels_started: false,
            start_tunnels: tunnel_starter(services),
            events: None,
        }
    }
}

/// The production tunnel start: the core's once-per-launch auto start.
fn tunnel_starter(services: &Arc<AppServices>) -> TunnelStarter {
    let services = Arc::clone(services);
    Arc::new(move |cx: &mut Context<Prototype>| {
        let services = Arc::clone(&services);
        cx.spawn(async move |_, _| {
            if let Err(error) = actions::auto_start_tunnels(&services).await {
                eprintln!("tterm-gpui: failed to auto-start the tunnels: {error}");
            }
        })
        .detach();
    })
}

impl Prototype {
    /// Asks the vault whether saved passwords need a password before anything
    /// connects, and holds the restored SSH tabs and the auto tunnels until
    /// the answer or the user's dismissal.
    pub(in crate::app::window) fn begin_startup_vault_check(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.subscribe_startup_unlock(window, cx);
        if self.ui.startup_unlock.resolved {
            return;
        }
        let prompt_unlock_on_startup = self
            .factory
            .config
            .read(cx)
            .prompt_unlock_vault_on_startup();
        let dismissed = self.ui.startup_unlock.dismissed;
        let vault = Arc::clone(&self.ui.startup_unlock.vault);
        let handle = window.window_handle();
        cx.spawn(async move |prototype, cx| {
            let status = vault.status().await;
            let _ = handle.update(cx, |_, window, cx| {
                let _ = prototype.update(cx, |prototype, cx| {
                    prototype.apply_startup_vault_status(
                        status,
                        prompt_unlock_on_startup,
                        dismissed,
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
    }

    /// The startup prompt, painted above the workspace modals.
    pub(in crate::app::window) fn startup_unlock_overlay(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        self.ui.startup_unlock.dialog.read(cx).element(window, cx)
    }

    /// Offers the key to the startup prompt.
    ///
    /// The prompt owns the keyboard while it is open, so it claims every key
    /// and nothing behind it reacts; the prompt itself only stops the keys it
    /// answers, which leaves ordinary typing with the password field.
    pub(in crate::app::window) fn startup_unlock_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ui.startup_unlock.dialog.read(cx).is_open() {
            return false;
        }
        self.ui.startup_unlock.dialog.update(cx, |dialog, cx| {
            dialog.handle_key_down(event, window, cx);
        });
        true
    }

    /// Activates each restored pane once, only after visibility and vault policy allow it.
    pub(in crate::app::window) fn activate_restored_panes(&mut self, cx: &mut Context<Self>) {
        if self.ui.startup_unlock.deferred_ssh.is_empty() {
            return;
        }
        let visible = self.visible_ids();
        let all = self
            .factory
            .config
            .read(cx)
            .config()
            .startup_session_restore_mode
            == "all";
        let deferred = std::mem::take(&mut self.ui.startup_unlock.deferred_ssh);
        for (internal, launch) in deferred {
            if self.tabs.get(internal).is_none() {
                continue;
            }
            if (launch.is_ssh() && !self.ui.startup_unlock.resolved)
                || (!all && !visible.contains(&internal))
            {
                self.ui.startup_unlock.deferred_ssh.push((internal, launch));
                continue;
            }
            let tab = self
                .factory
                .open_launch(internal, launch, &self.ui.locale, cx);
            if let Some(slot) = self.tabs.get_mut(internal) {
                *slot = tab;
            }
        }
    }

    /// Subscribes the window to the prompt's events, once the window exists.
    fn subscribe_startup_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.startup_unlock.events.is_some() {
            return;
        }
        let dialog = self.ui.startup_unlock.dialog.clone();
        let events = cx.subscribe_in(&dialog, window, |prototype, _, event, window, cx| {
            prototype.handle_startup_unlock_event(event, window, cx);
        });
        self.ui.startup_unlock.events = Some(events);
    }

    /// Applies the vault status the startup check read.
    fn apply_startup_vault_status(
        &mut self,
        status: Result<SecretBackendStatus, String>,
        prompt_unlock_on_startup: bool,
        dismissed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ui.startup_unlock.resolved {
            return;
        }
        match status {
            Ok(status)
                if should_prompt_startup_vault_unlock(
                    &status,
                    prompt_unlock_on_startup,
                    dismissed,
                ) =>
            {
                self.ui.startup_unlock.dialog.update(cx, |dialog, cx| {
                    dialog.open(status, StartupUnlockVariant::Startup, window, cx);
                });
            }
            Ok(_) => self.resolve_startup_vault(window, cx),
            Err(error) => {
                // A status that cannot be read must not keep the workspace
                // offline for the rest of the session, so the gate opens and
                // the reason is logged.
                eprintln!(
                    "tterm-gpui: could not read the saved-password status at startup: {error}"
                );
                self.resolve_startup_vault(window, cx);
            }
        }
    }

    /// Opens the gate: the auto tunnels start and every waiting SSH tab opens
    /// in place.
    fn resolve_startup_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ui.startup_unlock.resolved = true;
        self.start_startup_tunnels(cx);
        if !self.ui.startup_unlock.deferred_ssh.is_empty() {
            self.refresh_panes(Vec::new(), window, cx);
            self.publish_workspace(cx);
        }
    }

    /// Asks the tunnel service to start its auto rules, once per window.
    fn start_startup_tunnels(&mut self, cx: &mut Context<Self>) {
        if self.ui.startup_unlock.tunnels_started {
            return;
        }
        self.ui.startup_unlock.tunnels_started = true;
        let starter = Arc::clone(&self.ui.startup_unlock.start_tunnels);
        starter(cx);
    }

    /// Announces an unlock and opens the gate, or records a dismissal.
    fn handle_startup_unlock_event(
        &mut self,
        event: &StartupUnlockEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            StartupUnlockEvent::Unlocked { migrated } => {
                let (title_key, description_key) = if *migrated {
                    (
                        keys::security::MIGRATED,
                        keys::security::MIGRATED_DESCRIPTION,
                    )
                } else {
                    (
                        keys::security::UNLOCKED,
                        keys::security::UNLOCKED_DESCRIPTION,
                    )
                };
                let title = self.startup_unlock_text(title_key, cx);
                let description = self.startup_unlock_text(description_key, cx);
                self.push_toast(ToastVariant::Success, title, Some(description), cx);
                self.resolve_startup_vault(window, cx);
            }
            StartupUnlockEvent::Dismissed => {
                self.ui.startup_unlock.dismissed = true;
                self.resolve_startup_vault(window, cx);
            }
        }
    }

    /// One catalogue label in the window's language.
    fn startup_unlock_text(&self, key: TranslationKey, cx: &App) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a startup unlock label: {error}");
            key.as_str().to_string()
        })
    }
}

impl TabFactory {
    /// Builds the inert tab a restored SSH tab waits in until the vault
    /// resolves.
    ///
    /// It keeps every saved field and the title the tab will have after it
    /// opens, but starts no session, so nothing connects while saved
    /// passwords are locked.
    pub(in crate::app::window) fn open_deferred_ssh(
        &self,
        id: usize,
        launch: &TabLaunch,
        cx: &mut Context<Prototype>,
    ) -> WindowTab {
        let connection = (!launch.is_ssh())
            .then(|| launch.connection_options().ok())
            .flatten();
        let search = picker::ConnectionLabel::new_parts(launch.search_kind(), connection.as_ref());
        let (saved, custom_title) = tab_titles::named_launch_tab(
            tab_icons_sync::shell_named(launch.saved().clone(), connection.as_ref()),
            launch.is_restored(),
        );
        let palette = self.palette_for_tab(&saved, cx);
        let agent_resume = failed_tab::saved_agent_resume(&saved);
        let config = self.config.read(cx).config().clone();
        let services = self.sessions.services();
        let font = self.shared_font(cx);
        let terminal = Arc::new(Terminal::new(Config::default(), INITIAL_GRID, INITIAL_CELL));
        let view = cx.new(|cx| {
            TerminalView::new(
                cx,
                terminal,
                TerminalViewConfig {
                    font,
                    palette: self.view_palette(&palette, cx),
                    cursor_animation: self.shared_cursor_animation(cx),
                    ..TerminalViewConfig::default()
                },
            )
        });
        WindowTab {
            pending_connection: None,
            saved_id: launch.saved_id().to_string(),
            saved,
            custom_title,
            default_shell: launch.is_default_shell(),
            may_resume_agent: launch.may_resume_agent(),
            agent_resume,
            agent_resume_controller: None,
            search,
            fallback_key: if launch.is_ssh() {
                keys::TAB_SSH
            } else {
                keys::TAB_TERMINAL
            },
            view,
            search_bar: None,
            // Nothing is connected yet, so the tab has no binding to enter or
            // leave and no controller watching a session.
            binding: None,
            title: Arc::new(Mutex::new(None)),
            paste_controller: None,
            context_menu: None,
            server_monitor: None,
            // A deferred tab has no session and so no serial bar.
            serial_bar: None,
            password_prompt: password_prompt::idle_password_prompt(
                format!("gpui-{id}"),
                0,
                services,
                &config,
            ),
            predictive_echo: predictive_echo::PredictiveEchoController::idle(&config),
        }
    }
}

#[cfg(test)]
mod tests;
