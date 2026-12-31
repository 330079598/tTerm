//! Unit tests for approval request construction in the GPUI backend.

use std::time::Duration;

use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::mcp::{ConfirmSpec, McpAccessLevel, ToolClass};
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_mcp::backend::{ConnectionInfo, ProgressReporter, ToolCallContext};

use super::approval::{approval_request, temporary_grant_eligible};
use super::read::spawn_progress_heartbeat;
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

#[tokio::test]
async fn progress_heartbeat_reports_increasing_updates_and_stops_on_drop() {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let progress = ProgressReporter::new(serde_json::json!(7), move |params| {
        let _ = sender.send(params);
    });
    let heartbeat = spawn_progress_heartbeat(progress, Duration::from_millis(15))
        .expect("enabled progress should spawn a heartbeat");
    let first = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .expect("first progress update timed out")
        .expect("progress channel closed");
    let second = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
        .await
        .expect("second progress update timed out")
        .expect("progress channel closed");
    let first_value = first["progress"].as_f64().expect("numeric progress");
    let second_value = second["progress"].as_f64().expect("numeric progress");
    assert!(second_value > first_value);
    assert_eq!(first["progressToken"], serde_json::json!(7));
    assert!(
        first["message"]
            .as_str()
            .is_some_and(|message| message.contains("1s"))
    );
    drop(heartbeat);
    tokio::time::sleep(Duration::from_millis(5)).await;
    while receiver.try_recv().is_ok() {}
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(receiver.try_recv().is_err());
}

#[test]
fn pending_approval_cannot_follow_a_retargeted_or_revoked_host() {
    use crate::mcp::auth::{check_access, validate_approval};
    use tterm_mcp::backend::AccessPhase;
    let mut request = call();
    request.sudo_requested = false;
    let mut before = catalog();
    before.settings.default_access = McpAccessLevel::Confirm;
    let mut now = catalog();
    now.settings = before.settings.clone();
    assert!(validate_approval(&before, &now, &request).is_ok());
    assert!(
        check_access(
            &now,
            &request,
            &[],
            0,
            AccessPhase::Execute { approved: false }
        )
        .is_err()
    );
    now.hosts[0].summary.port = Some(2200);
    assert!(validate_approval(&before, &now, &request).is_err());
    now.hosts = before.hosts.clone();
    now.settings.access_ceiling = McpAccessLevel::ReadOnly;
    assert!(validate_approval(&before, &now, &request).is_err());
    now.settings = before.settings.clone();
    now.hosts.clear();
    assert!(validate_approval(&before, &now, &request).is_err());
}

#[test]
fn sftp_preview_requires_write_eligibility_before_confirmation() {
    use crate::mcp::auth::check_access;
    use tterm_mcp::backend::AccessPhase;
    let mut request = call();
    request.sudo_requested = false;
    request.tool_class = ToolClass::Write;
    for tool in ["sftp_upload", "sftp_download", "sftp_write"] {
        request.tool_name = tool.into();
        let mut now = catalog();
        now.settings.allowed_local_paths.push("/allowed".into());
        now.settings.default_access = McpAccessLevel::ReadOnly;
        assert!(check_access(&now, &request, &[], 0, AccessPhase::Preview).is_err());
        now.settings.default_access = McpAccessLevel::Confirm;
        if tool != "sftp_write" {
            now.settings.allowed_local_paths.clear();
            assert!(check_access(&now, &request, &[], 0, AccessPhase::Preview).is_err());
            now.settings.allowed_local_paths.push("/allowed".into());
        }
        assert!(check_access(&now, &request, &[], 0, AccessPhase::Preview).is_ok());
        now.settings.capabilities.sftp = false;
        assert!(check_access(&now, &request, &[], 0, AccessPhase::Preview).is_err());
    }
}
