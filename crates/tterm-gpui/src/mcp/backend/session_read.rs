//! Preparation of the `read_session` approval preview in the GPUI backend.

use serde_json::Value;
use tterm_core::core::blocking::run_blocking;
use tterm_core::events::AppEvent;
use tterm_core::events::mcp::{McpEvent, SessionReadPreview};
use tterm_core::mcp::TOOL_READ_SESSION;
use tterm_core::mcp::redact::redact_text;
use tterm_mcp::backend::{ConnectionInfo, ToolCallContext};
use tterm_mcp::tools::sessions::{ReadSessionRequest, SessionText, unavailable_session_message};

use crate::mcp::catalog::Catalog;
use crate::mcp::sessions::{
    build_session_read_preview, filter_visible_sessions, read_snapshot_text, resolve_session,
    session_text,
};

use super::GpuiMcpBackend;

impl GpuiMcpBackend {
    /// Resolves the tab a confirmed `read_session` call will read.
    ///
    /// A session that disappeared, an invalid argument or a host mismatch
    /// denies the call before a dialog can open with a misleading target.
    pub(super) async fn prepare_session_read(
        &self,
        catalog: &Catalog,
        call: &ToolCallContext,
    ) -> Result<Option<SessionReadPreview>, String> {
        if call.tool_name != TOOL_READ_SESSION {
            return Ok(None);
        }
        let snapshots = self.pump.snapshot().await?;
        let (preview, host_id) =
            build_session_read_preview(snapshots, catalog, &call.connection, &call.arguments)?;
        if host_id != call.host_id {
            let requested = call
                .arguments
                .get("session")
                .and_then(Value::as_str)
                .unwrap_or(&preview.session_id);
            return Err(unavailable_session_message(requested));
        }
        Ok(Some(preview))
    }

    pub(super) async fn read_session_call(
        &self,
        request: ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SessionText, String> {
        let catalog = self.load_catalog().await?;
        if !catalog.settings.enabled || !catalog.settings.capabilities.sessions {
            return Err("MCP session access is disabled.".into());
        }
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        let snapshot = resolve_session(&visible, connection, &request.session)?.clone();
        let mode = request.mode;
        let lines = request.lines;
        let render_snapshot = snapshot.clone();
        let render =
            run_blocking(move || read_snapshot_text(&render_snapshot, mode, lines)).await?;
        let secrets = self.secret_values().await;
        let text = redact_text(&render.text, &secrets);
        let result = session_text(&snapshot, render, text);
        if let Err(error) = self
            .services
            .shared
            .events
            .emit(AppEvent::Mcp(McpEvent::SessionRead {
                tab_id: snapshot.id.clone(),
            }))
        {
            eprintln!("tterm-gpui: failed to report an MCP tab read: {error}");
        }
        Ok(result)
    }
}
