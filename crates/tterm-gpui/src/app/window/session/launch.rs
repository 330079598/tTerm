//! Startup settings and the values the workspace root is built from.

use std::rc::Rc;

use gpui_kit::Entity;
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::config::AppConfig;
use tterm_core::config::app_config_normalize::normalize_loaded_config;
use tterm_core::events::AppEvent;
use tterm_terminal_view::input::keyboard::EncoderConfig;

use super::super::super::command::CommandSpec;
use super::super::super::keymap::KeymapRouter;
use super::super::{ConfigState, Locale, SessionManager};
use super::session_workspace::StartupWorkspace;
use crate::app_window::theme::ResolvedTheme;

pub(in crate::app::window) struct PrototypeStartup {
    pub(in crate::app::window) command: CommandSpec,
    pub(in crate::app::window) workspace: StartupWorkspace,
    pub(in crate::app::window) sessions: Rc<SessionManager>,
    pub(in crate::app::window) events: UnboundedReceiver<AppEvent>,
    pub(in crate::app::window) keyboard: EncoderConfig,
    pub(in crate::app::window) keymap: Rc<KeymapRouter>,
    pub(in crate::app::window) locale: Entity<Locale>,
    pub(in crate::app::window) config: Entity<ConfigState>,
    pub(in crate::app::window) theme: ResolvedTheme,
}

/// Normalizes a loaded config, or starts from the normalized defaults when
/// the strict reader rejects the file. The Tauri frontend makes the same
/// fallback in `ConfigContext`.
pub(in crate::app::window) fn startup_config(loaded: Result<AppConfig, String>) -> AppConfig {
    let normalized = loaded.and_then(|config| {
        normalize_loaded_config(&config)
            .map_err(|error| format!("Failed to normalize config: {error}"))
    });
    normalized.unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to load config, using defaults: {error}");
        default_startup_config()
    })
}

fn default_startup_config() -> AppConfig {
    match normalize_loaded_config(&AppConfig::default()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("tterm-gpui: failed to normalize the default config: {error}");
            AppConfig::default()
        }
    }
}
