//! Sudo policy configuration and evaluation for `FakeBackend`.

use std::collections::HashSet;

use super::support::lock;
use super::{FakeBackend, FakeState};
use crate::backend::Authorization;
use crate::backend::ToolCallContext;
use tterm_core::mcp::policy::decide;
use tterm_core::mcp::{ConfirmSpec, HostGrant, McpAccessLevel, PolicyDecision, PolicyInput};

/// Sudo-related configuration and observations held by the fake backend.
#[derive(Default)]
pub(super) struct SudoPolicyState {
    sudo_allowed_hosts: HashSet<String>,
    protected_hosts: HashSet<String>,
    policy_inputs: Vec<PolicyInput>,
    confirm_specs: Vec<ConfirmSpec>,
}

impl FakeBackend {
    /// Sets whether one fake host allows MCP sudo elevation.
    pub fn set_host_sudo_allowed(&self, host_id: &str, allowed: bool) {
        let mut state = lock(&self.inner.state);
        if allowed {
            state
                .sudo_policy
                .sudo_allowed_hosts
                .insert(host_id.to_string());
        } else {
            state.sudo_policy.sudo_allowed_hosts.remove(host_id);
        }
    }

    /// Marks one fake host as protected (production).
    pub fn set_host_protected(&self, host_id: &str, protected: bool) {
        let mut state = lock(&self.inner.state);
        if protected {
            state
                .sudo_policy
                .protected_hosts
                .insert(host_id.to_string());
        } else {
            state.sudo_policy.protected_hosts.remove(host_id);
        }
    }

    /// The policy inputs assembled from authorize calls that requested sudo.
    pub fn policy_inputs(&self) -> Vec<PolicyInput> {
        lock(&self.inner.state).sudo_policy.policy_inputs.clone()
    }

    /// The confirmation specs produced by sudo policy decisions.
    pub fn confirm_specs(&self) -> Vec<ConfirmSpec> {
        lock(&self.inner.state).sudo_policy.confirm_specs.clone()
    }
}

pub(super) fn authorize_sudo_call(
    state: &mut FakeState,
    call: &ToolCallContext,
) -> Option<Authorization> {
    if !call.sudo_requested {
        return None;
    }
    let host_id = call.host_id.clone();
    let host = host_id
        .as_deref()
        .and_then(|id| state.hosts.iter().find(|host| host.summary.id == id));
    let host_grant = HostGrant {
        access: host
            .map(|host| host.summary.access)
            .unwrap_or(McpAccessLevel::Hidden),
        protected: host_id
            .as_deref()
            .is_some_and(|id| state.sudo_policy.protected_hosts.contains(id)),
        sudo_allowed: host_id
            .as_deref()
            .is_some_and(|id| state.sudo_policy.sudo_allowed_hosts.contains(id)),
    };
    let input = PolicyInput {
        enabled: true,
        host_id: host_id.clone(),
        host_group_path: host.and_then(|host| host.summary.group_path.clone()),
        is_remote: call.connection.is_remote,
        host_grant,
        tool_class: call.tool_class,
        tool_name: Some(call.tool_name.clone()),
        global_ceiling: McpAccessLevel::FullyTrusted,
        client_narrowing: call.connection.narrowing.clone().unwrap_or_default(),
        capabilities: state.capabilities,
        sudo_requested: call.sudo_requested,
        temporary_grants: Vec::new(),
        now_secs: 0,
    };
    let decision = decide(&input);
    state.sudo_policy.policy_inputs.push(input);
    let outcome = match decision {
        PolicyDecision::Deny(reason) => Authorization::Deny(reason),
        PolicyDecision::Allow => Authorization::Allow { approved: false },
        PolicyDecision::Confirm(spec) => {
            let reason = spec.reason.clone();
            state.sudo_policy.confirm_specs.push(*spec);
            match &state.authorization {
                Authorization::Allow { approved: true } => Authorization::Allow { approved: true },
                Authorization::Allow { approved: false } => Authorization::NeedsConfirm(reason),
                Authorization::Deny(message) => Authorization::Deny(message.clone()),
                Authorization::NeedsConfirm(message) => {
                    Authorization::NeedsConfirm(message.clone())
                }
                Authorization::TimedOut(message) => Authorization::TimedOut(message.clone()),
            }
        }
    };
    Some(outcome)
}
