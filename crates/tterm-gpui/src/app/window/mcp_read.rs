//! UI-thread tab snapshots for MCP and the application startup that owns the
//! endpoint.

use std::sync::Arc;

use gpui_kit::{AnyWindowHandle, App, Entity};
use tterm_core::services::AppServices;

use crate::mcp::endpoint_host::McpEndpointHost;
use crate::mcp::pump::{PumpHandle, SnapshotRequest, TabSnapshot};

use super::Prototype;

impl Prototype {
    /// Copies lightweight tab metadata and each tab's shared terminal model.
    pub(in crate::app) fn mcp_tab_snapshots(&self, cx: &App, window_id: &str) -> Vec<TabSnapshot> {
        let locale = self.ui.locale.read(cx);
        let active_id = self.tabs.active_id();
        let mut snapshots = Vec::new();
        for (tab_id, tab) in self.tabs.ordered() {
            let Some(binding) = tab.binding.as_ref() else {
                continue;
            };
            let Some(session) = binding.session() else {
                continue;
            };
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
            snapshots.push(TabSnapshot {
                id: binding.tab_id().to_string(),
                title: tab.display_title(locale),
                kind: kind.to_string(),
                host_id,
                is_active: tab_id == active_id,
                window_id: (!window_id.is_empty()).then(|| window_id.to_string()),
                last_active_at: None,
                working_directory,
                session_nonce: Some(u64::from(session.session_nonce())),
                model: session.model(),
            });
        }
        snapshots
    }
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
    let pump = PumpHandle::new(sender);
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
