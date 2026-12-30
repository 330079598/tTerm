//! Pure MCP authorization policy.
//!
//! The decision depends only on the master switch, the host grant, the tool
//! class, the global ceiling, the production guard, capability toggles,
//! client narrowing and active temporary grants. No UI or I/O is touched.

use super::host_view;
use super::{ClientNarrowing, ConfirmSpec, McpAccessLevel, PolicyDecision, PolicyInput, ToolClass};

/// Protected production hosts can never be granted above this level.
pub const PRODUCTION_CAP: McpAccessLevel = McpAccessLevel::Confirm;

/// Remote connections can never be granted above this level.
pub const REMOTE_CAP: McpAccessLevel = McpAccessLevel::Confirm;

/// The result before a decision is turned into a public `PolicyDecision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AccessOutcome {
    Allow,
    Confirm,
    Deny(&'static str),
}

/// The effective access level after every cap is applied.
///
/// This is `min(host_grant, global_ceiling, client_narrowing, production_cap)`.
pub fn effective_level(
    host_access: McpAccessLevel,
    global_ceiling: McpAccessLevel,
    narrowing: &ClientNarrowing,
    protected: bool,
) -> McpAccessLevel {
    let mut level = host_access.min(global_ceiling);
    if let Some(max_access) = narrowing.max_access {
        level = level.min(max_access);
    }
    if protected {
        level = level.min(PRODUCTION_CAP);
    }
    level
}

/// The grant table from design section 9.3.
fn table_outcome(level: McpAccessLevel, tool_class: ToolClass) -> AccessOutcome {
    use McpAccessLevel::*;
    use ToolClass::*;
    match (level, tool_class) {
        (Hidden, _) => AccessOutcome::Deny(
            "This host is hidden from MCP. Ask the user to grant access in the AI access settings.",
        ),
        (_, Inventory) | (_, Read) | (_, UiHandoff) => AccessOutcome::Allow,
        (ReadOnly, Exec) => AccessOutcome::Deny(
            "This host only has read-only MCP access, which does not allow running commands.",
        ),
        (ReadOnly, Write) => AccessOutcome::Deny(
            "This host only has read-only MCP access, which does not allow modifying files or state.",
        ),
        (ReadOnly, SessionRead) => AccessOutcome::Confirm,
        (ReadOnly, SessionWrite) => AccessOutcome::Deny(
            "This host only has read-only MCP access, which does not allow writing to sessions.",
        ),
        (Confirm, Exec | Write | SessionRead | SessionWrite) => AccessOutcome::Confirm,
        (Trusted, Exec) => AccessOutcome::Allow,
        (Trusted, Write | SessionRead | SessionWrite) => AccessOutcome::Confirm,
        (FullyTrusted, Exec | Write) => AccessOutcome::Allow,
        (FullyTrusted, SessionRead | SessionWrite) => AccessOutcome::Confirm,
    }
}

/// Whether the access level permits the tool class at all, possibly after
/// confirmation.
pub fn permits(level: McpAccessLevel, tool_class: ToolClass) -> bool {
    !matches!(table_outcome(level, tool_class), AccessOutcome::Deny(_))
}

/// Whether using the tool class requires confirmation at this level.
pub fn requires_confirmation(level: McpAccessLevel, tool_class: ToolClass) -> bool {
    matches!(table_outcome(level, tool_class), AccessOutcome::Confirm)
}

/// Decides whether one tool call may run, must ask the user or is denied.
pub fn decide(input: &PolicyInput) -> PolicyDecision {
    if !input.enabled {
        return PolicyDecision::Deny(
            "MCP is disabled. Ask the user to turn it on in the AI access settings.".to_string(),
        );
    }
    if input.sudo_requested
        && let Some(reason) = sudo_hard_denial(input)
    {
        return PolicyDecision::Deny(reason.to_string());
    }
    if input.is_remote
        && let Some(reason) = remote_denial(input)
    {
        return PolicyDecision::Deny(reason.to_string());
    }
    let capability_allowed = match input.tool_name.as_deref() {
        Some(tool_name) => input.capabilities.allows_tool(tool_name),
        None => input.capabilities.allows_class(input.tool_class),
    };
    if !capability_allowed {
        return PolicyDecision::Deny(
            "This MCP capability is turned off in the AI access settings.".to_string(),
        );
    }
    if input.sudo_requested && input.tool_class == ToolClass::Exec && !input.capabilities.exec {
        return PolicyDecision::Deny(
            "Command execution is turned off in the AI access settings.".to_string(),
        );
    }
    if let Some(reason) = narrowing_group_denial(input) {
        return PolicyDecision::Deny(reason);
    }
    let mut level = effective_level(
        input.host_grant.access,
        input.global_ceiling,
        &input.client_narrowing,
        input.host_grant.protected,
    );
    if input.is_remote {
        level = level.capped_at(REMOTE_CAP);
    }
    let outcome = table_outcome(level, input.tool_class);
    if input.sudo_requested {
        if input.tool_class != ToolClass::Exec {
            return PolicyDecision::Deny(
                "Elevated sudo execution is only available for command execution.".to_string(),
            );
        }
        return match outcome {
            AccessOutcome::Deny(reason) => PolicyDecision::Deny(reason.to_string()),
            AccessOutcome::Allow | AccessOutcome::Confirm => {
                PolicyDecision::Confirm(Box::new(ConfirmSpec {
                    tool_class: input.tool_class,
                    host_id: input.host_id.clone(),
                    protected: input.host_grant.protected,
                    temporary_grant_eligible: false,
                    sudo: true,
                    reason: "Running a command with sudo elevation always requires approval."
                        .to_string(),
                    write_preview: None,
                    session_preview: None,
                    transfer_preview: None,
                }))
            }
        };
    }
    match outcome {
        AccessOutcome::Deny(reason) => PolicyDecision::Deny(reason.to_string()),
        AccessOutcome::Allow => PolicyDecision::Allow,
        AccessOutcome::Confirm => {
            if has_active_temporary_grant(input) {
                PolicyDecision::Allow
            } else {
                PolicyDecision::Confirm(Box::new(ConfirmSpec {
                    tool_class: input.tool_class,
                    host_id: input.host_id.clone(),
                    protected: input.host_grant.protected,
                    temporary_grant_eligible: !input.is_remote
                        && input.tool_class.temporary_grant_eligible(),
                    sudo: false,
                    reason: confirm_reason(input.tool_class),
                    write_preview: None,
                    session_preview: None,
                    transfer_preview: None,
                }))
            }
        }
    }
}

fn sudo_hard_denial(input: &PolicyInput) -> Option<&'static str> {
    if input.is_remote {
        return Some("Remote MCP connections cannot use sudo elevation.");
    }
    if input.host_grant.protected {
        return Some("Protected (production) hosts cannot use MCP sudo elevation.");
    }
    if !input.capabilities.sudo {
        return Some("Global MCP sudo elevation is turned off in the AI access settings.");
    }
    if !input.host_grant.sudo_allowed {
        return Some(
            "Sudo elevation is not enabled for this host. Enable it in the settings or use \
             stage_command so the user can run the command manually.",
        );
    }
    None
}

fn remote_denial(input: &PolicyInput) -> Option<&'static str> {
    if input.host_grant.protected && input.host_id.is_some() {
        return Some("Protected (production) hosts cannot be accessed by remote MCP clients.");
    }
    if input.tool_class == ToolClass::SessionWrite {
        return Some("Session write is disabled for remote MCP connections.");
    }
    if input
        .tool_name
        .as_deref()
        .is_some_and(is_privilege_escalation_tool)
    {
        return Some("Privilege elevation is disabled for remote MCP connections.");
    }
    None
}

fn is_privilege_escalation_tool(tool_name: &str) -> bool {
    let lower = tool_name.to_ascii_lowercase();
    lower.contains("sudo") || lower.contains("elevat") || lower.contains("privilege")
}

fn narrowing_group_denial(input: &PolicyInput) -> Option<String> {
    if input.client_narrowing.groups.is_empty() {
        return None;
    }
    let host_group = input.host_group_path.as_deref();
    let matched = input
        .client_narrowing
        .groups
        .iter()
        .any(|group| host_view::group_path_matches(host_group, group));
    if matched {
        None
    } else {
        Some(
            "This MCP client is limited to specific host groups that do not include this host."
                .to_string(),
        )
    }
}

fn has_active_temporary_grant(input: &PolicyInput) -> bool {
    if input.is_remote || !input.tool_class.temporary_grant_eligible() {
        return false;
    }
    input
        .temporary_grants
        .iter()
        .any(|grant| grant.is_active(input.host_id.as_deref(), input.tool_class, input.now_secs))
}

fn confirm_reason(tool_class: ToolClass) -> String {
    match tool_class {
        ToolClass::Exec => "Running commands requires approval.".to_string(),
        ToolClass::Write => "Modifying files or state requires approval.".to_string(),
        ToolClass::SessionRead => "Reading a terminal session requires approval.".to_string(),
        ToolClass::SessionWrite => {
            "Writing to a terminal session requires approval and cannot be temporarily allowed."
                .to_string()
        }
        _ => "This operation requires approval.".to_string(),
    }
}
