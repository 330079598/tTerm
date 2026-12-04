//! The security settings page's model, service calls and confirmation flows.
//!
//! The page is a native front end over the same core services the Tauri
//! commands use. Loading and every write run on the shared runtime, and the
//! model keeps the last error for each operation so the view can say what to
//! fix. The views themselves are added separately; this module owns the state
//! they render and the actions they run.

use std::sync::Arc;

use gpui_kit::{Context, Entity};
use tterm_core::services::AppServices;

use crate::config_state::ConfigState;

use self::state::SecuritySettingState;

pub mod actions;
mod operations;
pub mod state;
#[cfg(test)]
mod tests;
pub mod validation;

/// The security settings' loaded state and the async work that changes it.
pub struct SecuritySetting {
    pub(crate) services: Arc<AppServices>,
    pub(crate) config: Entity<ConfigState>,
    pub(crate) state: SecuritySettingState,
    pub(super) open: bool,
    /// Changes on every open and close, so a late result is dropped.
    pub(super) generation: u64,
}

impl SecuritySetting {
    /// Builds the page model over the shared services and live config.
    pub fn new(
        services: Arc<AppServices>,
        config: Entity<ConfigState>,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            services,
            config,
            state: SecuritySettingState::default(),
            open: false,
            generation: 0,
        }
    }

    /// The model the view renders.
    pub fn state(&self) -> &SecuritySettingState {
        &self.state
    }

    /// Loads the status and every list each time the page opens, so a change
    /// made elsewhere is never shown stale.
    pub fn open_page(&mut self, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.state = SecuritySettingState {
            prompt_unlock_on_startup: self.config.read(cx).prompt_unlock_vault_on_startup(),
            ..SecuritySettingState::default()
        };
        self.load(cx);
    }

    /// Whether the page can close without losing a running write. An open
    /// dialog that is not writing is dismissed by closing.
    pub fn can_close(&self) -> bool {
        !self.state.submitting()
    }

    /// Closes the page and forgets every secret it held.
    pub fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if !self.can_close() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.state = SecuritySettingState::default();
        self.open = false;
        cx.notify();
        true
    }
}
