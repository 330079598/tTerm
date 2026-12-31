//! GPUI MCP approval state and the backend's activity hooks.
//!
//! Temporary grants live in the runtime's shared `McpActivity` so the endpoint
//! snapshot, the approval dialog and later authorization all observe the same
//! live list. Pending approval requests stay scoped to the backend so a
//! disconnect or disconnect-all can cancel them before closing dialogs.

use std::sync::{Arc, Mutex, MutexGuard};

use tterm_core::mcp::{TemporaryGrant, ToolClass};

use tterm_mcp::backend::{AccessScope, ToolCallContext};
use tterm_mcp::endpoint::activity::ActivityGrant;

use super::approval::PendingApprovalQueue;
use super::backend::GpuiMcpBackend;

/// The pending approval queue owned by the GPUI backend.
#[derive(Default)]
pub(super) struct ApprovalState {
    pub(super) pending: PendingApprovalQueue,
}

/// Removes one pending approval when its approval future finishes or drops.
pub(super) struct ApprovalSlot {
    pub(super) state: Arc<Mutex<ApprovalState>>,
    pub(super) request_id: String,
}

impl Drop for ApprovalSlot {
    fn drop(&mut self) {
        lock_approvals(&self.state).pending.remove(&self.request_id);
    }
}

/// Locks the approval state even if a previous holder panicked.
pub(super) fn lock_approvals(state: &Mutex<ApprovalState>) -> MutexGuard<'_, ApprovalState> {
    state.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl GpuiMcpBackend {
    /// Read only grants bound to the current host and its effective policy.
    pub(super) fn active_grants(
        &self,
        catalog: &super::catalog::Catalog,
        call: &ToolCallContext,
        now_secs: u64,
    ) -> Vec<TemporaryGrant> {
        let Some(id) = call.host_id.as_deref() else {
            return Vec::new();
        };
        let Ok(scope) = super::auth::access_scope(catalog, id) else {
            return Vec::new();
        };
        self.activity
            .grants_for_connection(&call.connection.connection_id, now_secs, &scope)
    }

    /// Records a new temporary grant in the runtime activity state.
    pub(crate) fn record_grant(
        &self,
        call: &ToolCallContext,
        host_name: Option<String>,
        grant: TemporaryGrant,
        scope: AccessScope,
    ) {
        self.activity.record_grant(
            &call.connection.connection_id,
            call.connection.client_name.clone(),
            host_name,
            grant,
            scope,
        );
    }

    /// Lists active temporary grants, pruning expired ones from the state.
    pub(crate) fn list_active_grants(&self) -> Vec<ActivityGrant> {
        self.activity.list_active_grants()
    }

    /// Revokes one temporary grant identified by connection, host and class.
    pub(crate) fn revoke_grant(
        &self,
        connection_id: &str,
        host_id: &str,
        tool_class: ToolClass,
    ) -> bool {
        self.activity
            .revoke_grant(connection_id, host_id, tool_class)
    }

    /// Removes every temporary grant, used by disconnect all and stop.
    pub(crate) fn clear_grants(&self) {
        self.activity.clear_all_grants();
    }

    /// Cancels every pending approval prompt and dismisses its dialog.
    pub(crate) fn cancel_pending_approvals(&self) {
        let owners = {
            let mut state = lock_approvals(&self.approvals);
            state.pending.take_all()
        };
        let prompts = &self.services.shared.prompts;
        for owner in owners {
            prompts.cancel_owner(&owner);
        }
    }

    /// Closes the dedicated MCP exec, SFTP and metrics pools.
    pub(crate) async fn close_pools(&self) {
        self.exec.close_all().await;
        self.sftp.close_all().await;
        self.metrics.close_all().await;
    }
}
