//! The placeholder tab a workspace opens when its session cannot start.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::Entity;
use gpui_kit::prelude::*;
use tterm_core::agents::status::AgentResumeSession;
use tterm_core::config::AppConfig;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::Tab;
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::terminal::{Config, Terminal};
use tterm_terminal_view::view::font::TerminalFont;
use tterm_terminal_view::view::smooth_cursor::{CursorAnimationConfig, SmoothCursorMode};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use super::super::super::binding::TabBinding;
use super::super::super::binding::scoped::ConnectionState;
use super::super::session::predictive_echo;
use super::super::{INITIAL_CELL, INITIAL_GRID, Prototype, WindowTab};
use crate::app::window::connections::password_prompt;
use crate::app::window::tabs::picker;
use crate::app_window::theme::ResolvedTheme;

/// The parts of a failed launch needed to build its placeholder tab.
pub(in crate::app::window) struct FailedTab {
    pub(in crate::app::window) saved_id: String,
    pub(in crate::app::window) saved: Tab,
    /// Whether the user named this tab, so its title outranks its shell's.
    pub(in crate::app::window) custom_title: bool,
    pub(in crate::app::window) default_shell: bool,
    pub(in crate::app::window) may_resume_agent: bool,
    pub(in crate::app::window) agent_resume: Option<AgentResumeSession>,
    pub(in crate::app::window) binding: Option<Rc<TabBinding>>,
    pub(in crate::app::window) fallback_key: TranslationKey,
    pub(in crate::app::window) search: picker::ConnectionLabel,
    /// The serial control and send bars, when this failed tab was serial.
    pub(in crate::app::window) serial_bar:
        Option<Entity<crate::app::window::connections::serial::SerialTabBar>>,
    /// The localized line that invites the press that tries the connection again.
    pub(in crate::app::window) press_any_key_hint: Option<String>,
}

/// Builds a local view that shows the launch error instead of a session.
///
/// The placeholder draws with the shared config font, so a failed launch does
/// not fall back to the platform size while every other pane uses the user's
/// choice.
pub(in crate::app::window) fn failed(
    cx: &mut Context<Prototype>,
    tab: FailedTab,
    error: String,
    font: TerminalFont,
    palette: TerminalPalette,
    services: Arc<AppServices>,
    config: &AppConfig,
) -> WindowTab {
    eprintln!("tterm-gpui: {error}");
    let (prompt_tab_id, prompt_nonce) = tab
        .binding
        .as_ref()
        .map(|binding| {
            (
                binding.tab_id().to_string(),
                binding.scoped_state().session_nonce(),
            )
        })
        .unwrap_or_default();
    // An SSH or serial tab that could not open is still a connection: its pane
    // has to say why, wait for the press that tries again and keep the IME
    // from taking that press.
    let is_connection = tab
        .binding
        .as_ref()
        .is_some_and(|binding| binding.is_ssh() || binding.is_serial());
    // The pane's alert reads the failure from the generation that could not
    // start, so the tab can be retried or replaced without losing its slot.
    if let Some(binding) = tab.binding.as_ref() {
        let session_nonce = binding.scoped_state().session_nonce();
        binding.set_start_error(session_nonce, Some(error.clone()));
        if is_connection {
            binding.set_connection_state(session_nonce, ConnectionState::Error);
            binding.set_waiting_for_reconnect(session_nonce, true);
        }
    }
    let terminal = Arc::new(Terminal::new(Config::default(), INITIAL_GRID, INITIAL_CELL));
    terminal.write(format!("\x1b[31m[{error}]\x1b[0m\r\n").as_bytes());
    if is_connection && let Some(hint) = tab.press_any_key_hint.as_deref() {
        terminal.write(format!("\x1b[36m{hint}\x1b[0m").as_bytes());
    }
    let view_palette = ResolvedTheme::view_palette(
        &palette,
        config.window_blur,
        config.window_blur_cells,
        config.window_opacity_percent,
    );
    let view = cx.new(|cx| {
        TerminalView::new(
            cx,
            terminal,
            TerminalViewConfig {
                font,
                palette: view_palette,
                cursor_animation: CursorAnimationConfig {
                    mode: SmoothCursorMode::from_config(&config.cursor_smooth_animation),
                    trail: config.cursor_trail,
                },
                ..TerminalViewConfig::default()
            },
        )
    });
    if is_connection {
        view.update(cx, |view, cx| view.set_text_input_enabled(false, cx));
    }
    WindowTab {
        pending_connection: None,
        saved_id: tab.saved_id,
        saved: tab.saved,
        custom_title: tab.custom_title,
        default_shell: tab.default_shell,
        may_resume_agent: tab.may_resume_agent,
        agent_resume: tab.agent_resume,
        agent_resume_controller: None,
        search: tab.search,
        fallback_key: tab.fallback_key,
        view,
        search_bar: None,
        binding: tab.binding,
        title: Arc::new(Mutex::new(None)),
        paste_controller: None,
        context_menu: None,
        // A placeholder has no session to monitor.
        server_monitor: None,
        // A serial placeholder keeps the bar it would have mounted, so its
        // port controls stay in reach while the launch waits for a press.
        serial_bar: tab.serial_bar,
        password_prompt: password_prompt::idle_password_prompt(
            prompt_tab_id,
            prompt_nonce,
            services,
            config,
        ),
        // A placeholder has no session, so nothing can be predicted on it.
        predictive_echo: predictive_echo::PredictiveEchoController::idle(config),
    }
}

/// Reads the agent-resume record a saved tab carries, if it has one.
///
/// The record is untrusted saved data: a missing field, an unsupported shape
/// or a value [`AgentResumeSession`] rejects leaves the tab without a resume.
/// The core command builder still validates every field before anything is
/// written to the shell.
pub(in crate::app::window) fn saved_agent_resume(tab: &Tab) -> Option<AgentResumeSession> {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.saved_field("agentResume"))
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
}
