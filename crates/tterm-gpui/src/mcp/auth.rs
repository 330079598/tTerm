//! Authorization input assembly for the MCP backend.

use tterm_core::mcp::grants::resolve_host_grant;
use tterm_core::mcp::policy::decide;
use tterm_core::mcp::{
    ConfirmSpec, HostGrant, McpAccessLevel, PolicyDecision, PolicyInput, TOOL_CANCEL_JOB,
    TOOL_GET_JOB, TemporaryGrant,
};

use tterm_mcp::backend::{AccessPhase, AccessScope, ToolCallContext};
use tterm_mcp::tools::hosts::unavailable_host_message;

use super::catalog::{Catalog, map_capabilities};

/// The result of evaluating one call against the local policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CallAuthorization {
    /// The call may run without asking the user.
    Allow,
    /// The call is refused with a message for the agent.
    Deny(String),
    /// The call needs the approval dialog before it can run.
    Confirm(Box<ConfirmSpec>),
}

/// Decides whether one tool call may run using the loaded local policy.
pub(crate) fn authorize_call(
    catalog: &Catalog,
    call: &ToolCallContext,
    temporary_grants: &[TemporaryGrant],
    now_secs: u64,
) -> CallAuthorization {
    if matches!(
        call.tool_name.as_str(),
        tterm_core::mcp::TOOL_SFTP_UPLOAD | tterm_core::mcp::TOOL_SFTP_DOWNLOAD
    ) && catalog.settings.allowed_local_paths.is_empty()
    {
        return CallAuthorization::Deny("No local folders are allowed for MCP file transfers. Add a folder in the AI access settings.".into());
    }
    let job_poll = matches!(call.tool_name.as_str(), TOOL_GET_JOB | TOOL_CANCEL_JOB);
    let (host_grant, host_group_path) = match call.host_id.as_deref() {
        Some(host_id) => {
            let Some(record) = catalog
                .hosts
                .iter()
                .find(|record| record.summary.id == host_id)
            else {
                return CallAuthorization::Deny(unavailable_host_message(host_id));
            };
            let grant = resolve_host_grant(
                host_id,
                record.group_id.as_deref(),
                &catalog.groups,
                &catalog.grants,
                catalog.settings.default_access,
            );
            (grant, record.summary.group_path.clone())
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
        is_remote: call.connection.is_remote,
        host_grant,
        tool_class: call.tool_class,
        tool_name: Some(call.tool_name.clone()),
        global_ceiling: catalog.settings.access_ceiling,
        client_narrowing: narrowing,
        capabilities: map_capabilities(&catalog.settings.capabilities),
        sudo_requested: call.sudo_requested,
        temporary_grants: temporary_grants.to_vec(),
        now_secs,
    };
    if job_poll && call.host_id.is_none() {
        return CallAuthorization::Deny(
            "The job's host is missing. Background job access is denied.".into(),
        );
    }
    match decide(&input) {
        PolicyDecision::Allow => CallAuthorization::Allow,
        PolicyDecision::Deny(reason) => CallAuthorization::Deny(reason),
        PolicyDecision::Confirm(mut spec) => {
            if job_poll {
                return CallAuthorization::Allow;
            }
            spec.write_preview = call.write_preview.clone();
            spec.session_preview = call.session_preview.clone();
            spec.transfer_preview = call.transfer_preview.clone();
            CallAuthorization::Confirm(spec)
        }
    }
}

/// The grant and saved endpoint must stay the same across asynchronous work.
pub(super) fn check_access(
    catalog: &Catalog,
    call: &ToolCallContext,
    grants: &[TemporaryGrant],
    now: u64,
    phase: AccessPhase,
) -> Result<Option<AccessScope>, String> {
    match authorize_call(catalog, call, grants, now) {
        CallAuthorization::Deny(reason) => return Err(reason),
        CallAuthorization::Confirm(_)
            if matches!(phase, AccessPhase::Execute { approved: false }) =>
        {
            return Err(
                "The previous permission expired or changed. Request approval again.".into(),
            );
        }
        _ => {}
    }
    let Some(id) = call.host_id.as_deref() else {
        return Ok(None);
    };
    access_scope(catalog, id).map(Some)
}

/// Bind queued calls and temporary grants to the same saved target.
pub(super) fn access_scope(catalog: &Catalog, id: &str) -> Result<AccessScope, String> {
    let host = catalog
        .hosts
        .iter()
        .find(|r| r.summary.id == id)
        .ok_or_else(|| unavailable_host_message(id))?;
    let grant = resolve_host_grant(
        id,
        host.group_id.as_deref(),
        &catalog.groups,
        &catalog.grants,
        catalog.settings.default_access,
    );
    Ok(AccessScope {
        host: host.clone(),
        grant,
        ceiling: catalog.settings.access_ceiling,
    })
}

/// A decision is valid only for the target and the scope shown in the dialog.
pub(super) fn validate_approval(
    before: &Catalog,
    current: &Catalog,
    call: &ToolCallContext,
) -> Result<(), String> {
    let previous = check_access(before, call, &[], 0, AccessPhase::Preview)?;
    let actual = check_access(
        current,
        call,
        &[],
        0,
        AccessPhase::Execute { approved: true },
    )?;
    if previous != actual
        || (call.transfer_preview.is_some()
            && before.settings.allowed_local_paths != current.settings.allowed_local_paths)
        || (call.host_id.is_none()
            && (before.settings != current.settings
                || before.grants != current.grants
                || before.hosts != current.hosts
                || before.groups != current.groups))
    {
        return Err("The target or access policy changed while waiting for approval. Review the target and try again.".into());
    }
    Ok(())
}
