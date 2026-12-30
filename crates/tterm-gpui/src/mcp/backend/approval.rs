//! Approval request construction for the GPUI MCP backend.

use tterm_core::events::mcp::{McpApprovalRequest, SessionReadPreview};
use tterm_core::mcp::ConfirmSpec;
use tterm_mcp::backend::ToolCallContext;

use super::GpuiMcpBackend;
use crate::mcp::activity::lock_approvals;
use crate::mcp::catalog::Catalog;

/// The host display name shown in grants and the approval dialog.
pub(super) fn host_display_name(catalog: &Catalog, call: &ToolCallContext) -> Option<String> {
    let record = call.host_id.as_deref().and_then(|host_id| {
        catalog
            .hosts
            .iter()
            .find(|record| record.summary.id == host_id)
    });
    record
        .map(|record| record.summary.name.clone())
        .or_else(|| call.host_name.clone())
}

impl GpuiMcpBackend {
    /// Releases a closed connection's temporary grants and pending approvals.
    pub(super) fn connection_closed_call(&self, connection_id: &str) {
        self.connection_jobs_closed(connection_id);
        self.activity.clear_grants_for_connection(connection_id);
        let owners = {
            let mut state = lock_approvals(&self.approvals);
            state.pending.take_connection(connection_id)
        };
        let prompts = &self.services.shared.prompts;
        for owner in owners {
            prompts.cancel_owner(&owner);
        }
    }
}

/// Whether the dialog may offer a temporary grant for this confirmation.
///
/// Sudo confirmations always require one-off approval, even if a caller builds
/// a `ConfirmSpec` with the eligibility flag set.
pub(super) fn temporary_grant_eligible(spec: &ConfirmSpec, call: &ToolCallContext) -> bool {
    !spec.sudo
        && spec.temporary_grant_eligible
        && call.host_id.is_some()
        && call.tool_class.temporary_grant_eligible()
}

/// Builds the approval prompt payload for one confirmed tool call.
pub(super) fn approval_request(
    catalog: &Catalog,
    call: &ToolCallContext,
    spec: &ConfirmSpec,
    request_id: String,
    session_read_preview: Option<SessionReadPreview>,
) -> McpApprovalRequest {
    let record = call.host_id.as_deref().and_then(|host_id| {
        catalog
            .hosts
            .iter()
            .find(|record| record.summary.id == host_id)
    });
    let host_name = host_display_name(catalog, call);
    let host_group_path = record.and_then(|record| record.summary.group_path.clone());
    let host_address = record.and_then(|record| record.summary.host.clone());
    let temporary_grant_eligible = temporary_grant_eligible(spec, call);
    McpApprovalRequest {
        request_id,
        connection_id: call.connection.connection_id.clone(),
        tool_name: call.tool_name.clone(),
        tool_class: call.tool_class,
        host_id: call.host_id.clone(),
        host_name,
        host_group_path,
        host_address,
        protected: spec.protected,
        temporary_grant_eligible,
        sudo: spec.sudo,
        arguments: call.arguments.clone(),
        client_name: call.connection.client_name.clone(),
        client_version: call.connection.client_version.clone(),
        parent_name: call.connection.parent_name.clone(),
        reason: spec.reason.clone(),
        write_preview: spec.write_preview.clone(),
        session_preview: spec.session_preview.clone(),
        transfer_preview: spec.transfer_preview.clone(),
        session_read_preview,
    }
}
