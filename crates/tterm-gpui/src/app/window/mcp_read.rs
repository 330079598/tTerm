//! UI-thread tab snapshots for MCP and the application startup that owns the
//! endpoint.

use std::sync::Arc;

use gpui_kit::{AnyWindowHandle, App, Entity};
use tterm_core::services::AppServices;

use crate::locale::Locale;
use crate::mcp::endpoint_host::McpEndpointHost;
use crate::mcp::pump::{
    PumpHandle, SnapshotRequest, TabSnapshot, UiActionRequest, UiHandoffOutcome, UiHandoffRequest,
};

use super::Prototype;

impl Prototype {
    /// The services the window shares with its MCP endpoint and indicator.
    pub(crate) fn mcp_services(&self) -> Arc<AppServices> {
        self.factory.sessions.services()
    }

    /// The current UI theme, for surfaces rendered outside this module tree.
    pub(crate) fn mcp_theme(&self) -> tterm_ui::tokens::theme::Theme {
        self.ui.theme
    }

    /// The shared locale entity, for labels rendered outside this module tree.
    pub(crate) fn mcp_locale(&self) -> Entity<Locale> {
        self.ui.locale.clone()
    }
    /// Copies lightweight tab metadata and each tab's shared terminal model.
    pub(in crate::app) fn mcp_tab_snapshots(&self, cx: &App, window_id: &str) -> Vec<TabSnapshot> {
        let locale = self.ui.locale.read(cx);
        let active_id = self.tabs.active_id();
        let attention_store = self.factory.sessions.attention();
        let attention = attention_store.borrow();
        let mut snapshots = Vec::new();
        for (tab_id, tab) in self.tabs.ordered() {
            let Some(binding) = tab.binding.as_ref() else {
                continue;
            };
            let Some(session) = binding.session() else {
                continue;
            };
            // Plain network targets have no MCP grant model.
            if binding.network_connection().is_some() {
                continue;
            }
            let kind = if binding.is_ssh() {
                "ssh"
            } else if binding.is_serial() {
                "serial"
            } else {
                "local"
            };
            let host_id = if kind == "ssh" {
                binding.saved_profile_id()
            } else {
                None
            };
            let working_directory = binding.remote_cwd().or_else(|| {
                tab.saved
                    .connection
                    .as_ref()
                    .and_then(|connection| connection.cwd.clone())
            });
            let id = binding.tab_id().to_string();
            let is_active = tab_id == active_id;
            let agent_running = attention
                .tab_agent_status(std::slice::from_ref(&id))
                .is_some()
                || attention
                    .tab_running_agent(std::slice::from_ref(&id))
                    .is_some();
            let last_active_at = attention
                .tab_last_active_at(&id)
                .or_else(|| is_active.then(now_unix_secs));
            snapshots.push(TabSnapshot {
                id,
                title: tab.display_title(locale),
                kind: kind.to_string(),
                host_id,
                is_active,
                agent_running,
                window_id: (!window_id.is_empty()).then(|| window_id.to_string()),
                last_active_at,
                working_directory,
                session_nonce: Some(u64::from(session.session_nonce())),
                model: session.model(),
            });
        }
        snapshots
    }
}

/// The current time in Unix seconds, or zero if the system clock is before
/// the Unix epoch.
fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Starts the UI snapshot pump and installs the MCP endpoint controller for
/// the window. When the saved master switch is on, the endpoint starts; the
/// controller keeps it stoppable and removes its discovery file on quit.
pub(in crate::app::window) fn start_mcp(
    cx: &mut App,
    handle: AnyWindowHandle,
    prototype: Entity<Prototype>,
    services: Arc<AppServices>,
) {
    let window_id = format!("{:?}", handle.window_id());
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<SnapshotRequest>();
    let weak = prototype.downgrade();
    cx.spawn(async move |cx| {
        while let Some(request) = receiver.recv().await {
            let result = cx.update(|app| match weak.upgrade() {
                Some(prototype) => Ok(prototype.read(app).mcp_tab_snapshots(app, &window_id)),
                None => Err("The application window is not open.".to_string()),
            });
            request.reply(result);
        }
    })
    .detach();
    let (action_sender, mut action_receiver) =
        tokio::sync::mpsc::unbounded_channel::<UiActionRequest>();
    let action_weak = prototype.downgrade();
    cx.spawn(async move |cx| {
        while let Some(request) = action_receiver.recv().await {
            let (handoff, reply) = request.into_parts();
            let result = cx.update(|app| run_mcp_handoff(&action_weak, handle, handoff, app));
            let _ = reply.send(result);
        }
    })
    .detach();
    let pump = PumpHandle::with_actions(sender, action_sender);
    let host = Arc::new(McpEndpointHost::new(Arc::clone(&services), pump));
    McpEndpointHost::install(cx, Arc::clone(&host));
    let quit_host = Arc::clone(&host);
    cx.on_app_quit(move |_| {
        let host = Arc::clone(&quit_host);
        async move {
            if let Err(error) = host.stop().await {
                eprintln!("tterm-gpui: failed to stop the MCP endpoint: {error}");
            }
        }
    })
    .detach();
    let startup_host = Arc::clone(&host);
    cx.spawn(async move |_| {
        if let Err(error) = startup_host.start_if_enabled().await {
            eprintln!("tterm-gpui: failed to start the MCP endpoint: {error}");
        }
    })
    .detach();
}

/// Runs one typed handoff action on the window thread through its handle.
fn run_mcp_handoff(
    weak: &gpui_kit::WeakEntity<Prototype>,
    handle: AnyWindowHandle,
    request: UiHandoffRequest,
    app: &mut App,
) -> Result<UiHandoffOutcome, String> {
    let Some(prototype) = weak.upgrade() else {
        return Err("The application window is not open.".to_string());
    };
    handle
        .update(app, |_, window, cx| {
            prototype.update(cx, |prototype, cx| {
                prototype.perform_mcp_handoff(request, window, cx)
            })
        })
        .map_err(|_| "The application window is not open.".to_string())?
}
