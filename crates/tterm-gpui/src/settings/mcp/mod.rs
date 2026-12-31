//! The AI access (MCP) settings page: master switch, endpoint status, copy
//! configuration, default policy and per-host or per-group grants.
//!
//! File reads, file writes and endpoint start or stop run off the UI thread.
//! The page keeps the last error for each operation so the view can say what
//! to fix, and reloads the next MCP call automatically because the backend
//! rereads `mcp.json` and `mcp-grants.json` on every call.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Subscription, Task, Window};
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::config_state::ConfigState;
use crate::locale::Locale;

mod audit_clear;
mod audit_detail;
mod audit_ops;
mod audit_table;
mod audit_view;
pub(crate) mod grants_ops;
pub(crate) mod grants_state;
pub(crate) mod grants_view;
pub(crate) mod group_notice;
mod ids;
pub(crate) mod live_status;
mod local_paths_view;
pub(crate) mod operations;
mod policy_view;
pub(crate) mod remote_lan_ops;
mod remote_lan_view;
pub(crate) mod remote_ops;
mod remote_view;
mod risk_view;
mod setup;
mod state;
mod sudo_risk;
mod view;

pub(crate) use ids::*;

use self::state::{AuditInputs, McpSettingState, RemoteLanInputs, RemotePortInput, TimeoutInput};

/// The saved MCP settings, grants, hosts and endpoint status.
pub(crate) struct McpSetting {
    services: Arc<AppServices>,
    config_dir: PathBuf,
    download_dir: PathBuf,
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    state: McpSettingState,
    timeout: Option<TimeoutInput>,
    audit_inputs: Option<AuditInputs>,
    audit_detail: Option<audit_detail::AuditDetail>,
    remote_port: Option<RemotePortInput>,
    remote_lan: Option<RemoteLanInputs>,
    grants_search: Option<Entity<InputState>>,
    input_events: Vec<Subscription>,
    focus: FocusHandle,
    open: bool,
    generation: u64,
    audit_query: u64,
    revision: u64,
    reload_in_flight: bool,
    live_task: Option<Task<()>>,
    _locale_observer: Option<Subscription>,
}

impl McpSetting {
    pub(crate) fn new(
        services: Arc<AppServices>,
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&locale, |_, _, cx| cx.notify());
        let config_dir = services.shared.paths.config_dir.clone();
        let download_dir = services
            .shared
            .paths
            .download_dir
            .clone()
            .unwrap_or_else(|| services.shared.paths.data_dir.clone());
        Self {
            services,
            config_dir,
            download_dir,
            config,
            locale,
            theme,
            state: McpSettingState::default(),
            timeout: None,
            audit_inputs: None,
            audit_detail: None,
            remote_port: None,
            remote_lan: None,
            grants_search: None,
            input_events: Vec::new(),
            focus: cx.focus_handle(),
            open: false,
            generation: 0,
            audit_query: 0,
            revision: 0,
            reload_in_flight: false,
            live_task: None,
            _locale_observer: Some(observer),
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the page for this settings visit and reads everything again.
    pub(crate) fn open_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.refresh_status(cx);
            self.load_setup(cx);
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.reload_in_flight = false;
        self.stop_live_status();
        self.state = McpSettingState::default();
        self.timeout = None;
        self.audit_inputs = None;
        self.audit_detail = None;
        self.remote_port = None;
        self.remote_lan = None;
        self.grants_search = None;
        self.input_events.clear();
        self.refresh_status(cx);
        self.load(cx);
        self.load_setup(cx);
        self.load_audit(cx);
        self.start_live_status(cx);
        cx.notify();
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self) -> bool {
        !self.state.saving
    }

    /// Hides the page once no write is running.
    pub(crate) fn close_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if !self.can_close() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.reload_in_flight = false;
        self.stop_live_status();
        self.state = McpSettingState::default();
        self.timeout = None;
        self.audit_inputs = None;
        self.audit_detail = None;
        self.remote_port = None;
        self.remote_lan = None;
        self.grants_search = None;
        self.input_events.clear();
        self.open = false;
        cx.notify();
        true
    }

    pub(crate) fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        view::render(self, window, cx)
    }

    /// The active modal above the MCP settings page.
    pub(crate) fn dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.state.confirming_sudo_risk.is_some() {
            return Some(self.sudo_risk_dialog(window, cx));
        }
        if self.state.confirm_risk {
            return Some(risk_view::render(self, window, cx));
        }
        if self.state.confirming_remote_risk {
            return Some(self.remote_risk_dialog(window, cx));
        }
        if self.state.confirm_clear_audit {
            return Some(audit_clear::render(self, window, cx));
        }
        self.audit_detail
            .as_ref()
            .map(|detail| detail.render(self, window, cx))
    }

    /// Dismisses the open modal for Escape. Returns whether one was open.
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.confirming_sudo_risk.is_some() {
            self.cancel_sudo_risk(cx);
            return true;
        }
        if self.state.confirm_risk {
            self.cancel_risk(cx);
            return true;
        }
        if self.state.confirming_remote_risk {
            self.cancel_remote_risk(cx);
            return true;
        }
        if self.state.confirm_clear_audit {
            self.cancel_clear_audit(cx);
            return true;
        }
        if self.audit_detail.is_some() {
            self.close_audit_detail(window, cx);
            return true;
        }
        if self.state.grants_ui.close_level_menu() {
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    /// The interface scale the page follows, from the saved configuration.
    pub(crate) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an MCP label: {error}");
            key.as_str().to_string()
        })
    }

    pub(crate) fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        let arguments = [(name, value)];
        self.translated(cx, TranslationRequest::new(key).arguments(&arguments))
    }

    pub(crate) fn translated(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an MCP message: {error}");
                request.key.as_str().to_string()
            })
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> &McpSettingState {
        &self.state
    }
}
