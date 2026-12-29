//! Preparation of the `read_session` approval preview in the GPUI backend.

use serde_json::Value;
use tterm_core::events::mcp::SessionReadPreview;
use tterm_core::mcp::TOOL_READ_SESSION;
use tterm_mcp::backend::ToolCallContext;
use tterm_mcp::tools::sessions::unavailable_session_message;

use crate::mcp::catalog::Catalog;
use crate::mcp::sessions::build_session_read_preview;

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
}
