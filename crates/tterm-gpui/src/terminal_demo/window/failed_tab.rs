//! The placeholder tab a workspace opens when its session cannot start.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::prelude::*;
use tterm_core::agent_status::AgentResumeSession;
use tterm_core::config::AppConfig;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::Tab;
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::terminal::{Config, Terminal};
use tterm_terminal_view::view::font::TerminalFont;
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use super::super::binding::TabBinding;
use super::password_prompt;
use super::picker;
use super::predictive_echo;
use super::{INITIAL_CELL, INITIAL_GRID, Prototype, WindowTab};

/// The parts of a failed launch needed to build its placeholder tab.
pub(super) struct FailedTab {
    pub(super) saved_id: String,
    pub(super) saved: Tab,
    /// Whether the user named this tab, so its title outranks its shell's.
    pub(super) custom_title: bool,
    pub(super) default_shell: bool,
    pub(super) may_resume_agent: bool,
    pub(super) agent_resume: Option<AgentResumeSession>,
    pub(super) binding: Option<Rc<TabBinding>>,
    pub(super) fallback_key: TranslationKey,
    pub(super) search: picker::ConnectionLabel,
}

/// Builds a local view that shows the launch error instead of a session.
///
/// The placeholder draws with the shared config font, so a failed launch does
/// not fall back to the platform size while every other pane uses the user's
/// choice.
pub(super) fn failed(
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
    // The pane's alert reads the failure from the generation that could not
    // start, so the tab can be retried or replaced without losing its slot.
    if let Some(binding) = tab.binding.as_ref() {
        let session_nonce = binding.scoped_state().session_nonce();
        binding.set_start_error(session_nonce, Some(error.clone()));
    }
    let terminal = Arc::new(Terminal::new(Config::default(), INITIAL_GRID, INITIAL_CELL));
    terminal.write(format!("\x1b[31m[{error}]\x1b[0m\r\n").as_bytes());
    let view = cx.new(|cx| {
        TerminalView::new(
            cx,
            terminal,
            TerminalViewConfig {
                font,
                palette,
                ..TerminalViewConfig::default()
            },
        )
    });
    WindowTab {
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
        // A placeholder has no serial session either.
        serial_bar: None,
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
pub(super) fn saved_agent_resume(tab: &Tab) -> Option<AgentResumeSession> {
    tab.connection
        .as_ref()
        .and_then(|connection| connection.saved_field("agentResume"))
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
}
