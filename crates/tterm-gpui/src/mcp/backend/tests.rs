//! Unit tests for approval request construction in the GPUI backend.

use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::mcp::{ConfirmSpec, McpAccessLevel, ToolClass};
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_mcp::backend::{ConnectionInfo, ToolCallContext};

use super::approval::{approval_request, temporary_grant_eligible};
use crate::mcp::catalog::Catalog;

fn catalog() -> Catalog {
    Catalog {
        settings: McpSettings {
            enabled: true,
            default_access: McpAccessLevel::Hidden,
            access_ceiling: McpAccessLevel::Trusted,
            ..McpSettings::default()
        },
        grants: McpGrants::default(),
        hosts: vec![McpHostRecord {
            summary: SavedSshProfileSummary {
                id: "host-1".to_string(),
                name: "prod-web".to_string(),
                username: Some("deploy".to_string()),
                host: Some("prod-web.example.com".to_string()),
                port: Some(22),
                group_path: Some("prod / web".to_string()),
                auth_method: Some("key".to_string()),
                use_jump_host: None,
                jump_hosts: Vec::new(),
            },
            group_id: None,
        }],
        groups: Vec::new(),
        recent_connected_at: Default::default(),
    }
}

fn call() -> ToolCallContext {
    ToolCallContext {
        tool_name: "run_command".to_string(),
        tool_class: ToolClass::Exec,
        host_id: Some("host-1".to_string()),
        host_name: Some("prod-web".to_string()),
        arguments: serde_json::json!({ "command": "uptime" }),
        connection: ConnectionInfo::default(),
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        sudo_requested: true,
        call_id: None,
    }
}

fn confirm_spec(sudo: bool) -> ConfirmSpec {
    ConfirmSpec {
        tool_class: ToolClass::Exec,
        host_id: Some("host-1".to_string()),
        protected: false,
        temporary_grant_eligible: true,
        sudo,
        reason: "Running a command requires approval.".to_string(),
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
    }
}

#[test]
fn sudo_confirm_forces_temporary_grants_ineligible_and_carries_sudo() {
    let catalog = catalog();
    let call = call();
    let spec = confirm_spec(true);
    let prompt = approval_request(&catalog, &call, &spec, "request-1".to_string(), None);
    assert!(prompt.sudo);
    assert!(!prompt.temporary_grant_eligible);
    assert!(!temporary_grant_eligible(&spec, &call));
}

#[test]
fn non_sudo_confirm_keeps_temporary_grant_eligibility() {
    let catalog = catalog();
    let call = call();
    let spec = confirm_spec(false);
    let prompt = approval_request(&catalog, &call, &spec, "request-2".to_string(), None);
    assert!(!prompt.sudo);
    assert!(prompt.temporary_grant_eligible);
    assert!(temporary_grant_eligible(&spec, &call));
}
