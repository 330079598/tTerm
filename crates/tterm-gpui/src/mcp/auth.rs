//! Authorization input assembly for the MCP backend.

use tterm_core::mcp::grants::resolve_host_grant;
use tterm_core::mcp::policy::decide;
use tterm_core::mcp::{
    ConfirmSpec, HostGrant, McpAccessLevel, PolicyDecision, PolicyInput, TemporaryGrant,
};

use tterm_mcp::backend::ToolCallContext;

use super::catalog::{Catalog, map_capabilities};

/// The result of evaluating one call against the local policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallAuthorization {
    /// The call may run without asking the user.
    Allow,
    /// The call is refused with a message for the agent.
    Deny(String),
    /// The call needs the approval dialog before it can run.
    Confirm(ConfirmSpec),
}

/// Decides whether one tool call may run using the loaded local policy.
pub(crate) fn authorize_call(
    catalog: &Catalog,
    call: &ToolCallContext,
    temporary_grants: &[TemporaryGrant],
    now_secs: u64,
) -> CallAuthorization {
    let (host_grant, host_group_path) = match call.host_id.as_deref() {
        Some(host_id) => {
            let record = catalog
                .hosts
                .iter()
                .find(|record| record.summary.id == host_id);
            let grant = resolve_host_grant(
                host_id,
                record.and_then(|record| record.group_id.as_deref()),
                &catalog.groups,
                &catalog.grants,
                catalog.settings.default_access,
            );
            (
                grant,
                record.and_then(|record| record.summary.group_path.clone()),
            )
        }
        None => (HostGrant::new(McpAccessLevel::FullyTrusted), None),
    };
    let mut narrowing = call.connection.narrowing.clone().unwrap_or_default();
    if call.host_id.is_none() {
        // Group narrowing limits which hosts are listed and targeted; it does
        // not deny hostless inventory tools that have no host to place in a
        // group. The access-level cap still applies.
        narrowing.groups.clear();
    }
    let input = PolicyInput {
        enabled: catalog.settings.enabled,
        host_id: call.host_id.clone(),
        host_group_path,
        host_grant,
        tool_class: call.tool_class,
        tool_name: Some(call.tool_name.clone()),
        global_ceiling: catalog.settings.access_ceiling,
        client_narrowing: narrowing,
        capabilities: map_capabilities(&catalog.settings.capabilities),
        temporary_grants: temporary_grants.to_vec(),
        now_secs,
    };
    match decide(&input) {
        PolicyDecision::Allow => CallAuthorization::Allow,
        PolicyDecision::Deny(reason) => CallAuthorization::Deny(reason),
        PolicyDecision::Confirm(spec) => CallAuthorization::Confirm(spec),
    }
}
