use serde_json::{Value, json};
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::audit::{AuditAuthorization, AuditResult};
use tterm_core::mcp::{CapabilityToggles, McpAccessLevel, PHASE1_TOOL_NAMES, ToolClass};
use tterm_core::remote_exec::ExecOutcome;

use super::hosts::HostDetail;
use super::{
    ToolCallError, ToolCallResult, dispatch_tool, static_tool_specs, tool_class, visible_tool_specs,
};
use crate::backend::fake::{FakeBackend, test_host};
use crate::backend::{Authorization, CancelToken, ConnectionInfo, ProgressReporter, ToolsContext};
use crate::test_support::{TestConnection, call_request, initialize_request};

fn basic_fake() -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake
}

async fn call(
    fake: &FakeBackend,
    name: &str,
    arguments: Value,
) -> Result<ToolCallResult, ToolCallError> {
    let connection = ConnectionInfo::default();
    dispatch_tool(
        fake,
        &connection,
        name,
        Some(arguments),
        CancelToken::new(),
        ProgressReporter::disabled(),
    )
    .await
}

fn assert_invalid_params(result: Result<ToolCallResult, ToolCallError>, needle: &str) {
    match result {
        Err(ToolCallError::InvalidParams(message)) => {
            assert!(
                message.contains(needle),
                "{message} does not contain {needle}"
            );
        }
        other => panic!("expected invalid params containing {needle}, got {other:?}"),
    }
}

#[test]
fn static_specs_match_phase1_names_and_have_schemas() {
    let specs = static_tool_specs();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    assert_eq!(names, PHASE1_TOOL_NAMES.to_vec());
    for spec in &specs {
        assert!(
            !spec.description.is_empty(),
            "{} has no description",
            spec.name
        );
        assert!(
            spec.description.ends_with('.'),
            "{} description is not a sentence",
            spec.name
        );
        assert_eq!(spec.input_schema["type"], "object");
        assert_eq!(spec.output_schema["type"], "object");
        assert_eq!(tool_class(spec.name), Some(spec.class));
        assert!(!spec.name.starts_with("tterm_"));
    }
    let run_command = specs
        .iter()
        .find(|spec| spec.name == "run_command")
        .expect("run_command spec");
    assert_eq!(run_command.class, ToolClass::Exec);
    assert!(!run_command.annotations.read_only_hint);
    assert!(run_command.annotations.destructive_hint);
    assert!(run_command.annotations.open_world_hint);
    assert_eq!(
        run_command.input_schema["properties"]["timeout_secs"]["maximum"],
        600
    );
    assert_eq!(
        run_command.input_schema["properties"]["max_output_bytes"]["minimum"],
        1024
    );
}

#[test]
fn visible_specs_keep_inventory_tools_when_all_hosts_are_hidden() {
    let context = ToolsContext {
        capabilities: CapabilityToggles::default(),
        allowed_host_tools: Vec::new(),
    };
    let names: Vec<&str> = visible_tool_specs(&context)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        names,
        vec![
            "list_hosts",
            "list_sessions",
            "list_tunnels",
            "current_context"
        ]
    );
    let disabled = ToolsContext {
        capabilities: CapabilityToggles {
            sftp: false,
            tunnels: false,
            ..CapabilityToggles::default()
        },
        allowed_host_tools: vec!["run_command".to_string(), "sftp_list".to_string()],
    };
    let names: Vec<&str> = visible_tool_specs(&disabled)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(names.contains(&"run_command"));
    assert!(!names.contains(&"sftp_list"));
    assert!(!names.contains(&"list_tunnels"));
}

#[tokio::test]
async fn list_hosts_returns_text_and_structured_content_without_credentials() {
    let fake = basic_fake();
    let result = call(&fake, "list_hosts", json!({ "group": "prod/web" }))
        .await
        .expect("list_hosts succeeds");
    assert!(!result.is_error);
    let structured = result
        .structured_content
        .as_ref()
        .expect("structured content");
    assert_eq!(structured["hosts"][0]["id"], "host-1");
    assert_eq!(structured["hosts"][0]["access"], "confirm");
    let text = &result.content[0].text;
    assert!(text.contains("prod-web-1"), "{text}");
    let serialized = structured.to_string();
    for forbidden in [
        "password",
        "passphrase",
        "sudo_password",
        "private_key",
        "certificate",
        "login_script",
        "secret",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "credential-looking field {forbidden} appeared in {serialized}"
        );
    }
    let value = result.to_value();
    assert_eq!(value["content"][0]["type"], "text");
    assert!(value["structuredContent"].is_object());
}

#[tokio::test]
async fn hidden_hosts_do_not_appear_in_list_hosts_or_get_host() {
    let fake = basic_fake();
    fake.add_host(test_host("host-2", "secret-host", McpAccessLevel::Hidden));
    let result = call(&fake, "list_hosts", json!({}))
        .await
        .expect("list_hosts succeeds");
    let hosts = result.structured_content.expect("structured")["hosts"]
        .as_array()
        .expect("hosts array")
        .clone();
    assert_eq!(hosts.len(), 1);
    let error = call(&fake, "get_host", json!({ "host": "secret-host" }))
        .await
        .expect_err("hidden host should fail");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "No available host is named \"secret-host\". Use list_hosts to see the granted hosts."
                .to_string()
        )
    );
}

#[tokio::test]
async fn argument_bounds_are_protocol_errors() {
    let fake = basic_fake();
    assert_invalid_params(
        call(&fake, "run_command", json!({ "host": "host-1" })).await,
        "command",
    );
    assert_invalid_params(
        call(
            &fake,
            "run_command",
            json!({ "host": "host-1", "command": "uptime", "timeout_secs": 0 }),
        )
        .await,
        "timeout_secs",
    );
    assert_invalid_params(
        call(
            &fake,
            "run_command",
            json!({ "host": "host-1", "command": "uptime", "max_output_bytes": 512 }),
        )
        .await,
        "max_output_bytes",
    );
    let big_stdin = "x".repeat(65_537);
    assert_invalid_params(
        call(
            &fake,
            "run_command",
            json!({ "host": "host-1", "command": "cat", "stdin": big_stdin }),
        )
        .await,
        "stdin",
    );
    assert_invalid_params(
        call(&fake, "list_hosts", json!({ "limit": 501 })).await,
        "limit",
    );
    assert_invalid_params(
        call(
            &fake,
            "read_session",
            json!({ "session": "tab-1", "lines": 0 }),
        )
        .await,
        "lines",
    );
    assert_invalid_params(
        call(
            &fake,
            "read_session",
            json!({ "session": "tab-1", "mode": "bogus" }),
        )
        .await,
        "mode",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_read",
            json!({ "host": "host-1", "path": "/etc/hosts", "max_bytes": 1_048_577 }),
        )
        .await,
        "max_bytes",
    );
    assert_invalid_params(
        call(&fake, "sftp_list", json!({ "host": "host-1", "limit": 0 })).await,
        "limit",
    );
}

#[tokio::test]
async fn unknown_and_duplicate_hosts_report_actionable_errors() {
    let fake = basic_fake();
    let error = call(
        &fake,
        "run_command",
        json!({ "host": "missing", "command": "uptime" }),
    )
    .await
    .expect_err("unknown host should fail");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "No available host is named \"missing\". Use list_hosts to see the granted hosts."
                .to_string()
        )
    );
    fake.add_host(test_host("host-a", "web", McpAccessLevel::Confirm));
    fake.add_host(test_host("host-b", "web", McpAccessLevel::Confirm));
    let error = call(&fake, "get_host", json!({ "host": "web" }))
        .await
        .expect_err("duplicate name should fail");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(message.contains("2 hosts are named \"web\""), "{message}");
            assert!(message.contains("host-a"), "{message}");
            assert!(message.contains("host-b"), "{message}");
        }
        other => panic!("expected tool error, got {other:?}"),
    }
}

#[tokio::test]
async fn successful_list_hosts_records_one_audit_row() {
    let fake = basic_fake();
    let result = call(&fake, "list_hosts", json!({}))
        .await
        .expect("list_hosts succeeds");
    assert!(!result.is_error);
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.tool, "list_hosts");
    assert_eq!(record.authorization, AuditAuthorization::Allowed);
    assert_eq!(record.result, AuditResult::Success);
    assert!(record.created_at_ms >= 0);
    assert!(record.output_text.is_some());
    assert!(record.duration_ms >= 0);
    assert_eq!(record.arguments, json!({}));
}

#[tokio::test]
async fn denied_call_records_denied_audit_result() {
    let fake = basic_fake();
    fake.set_authorization(Authorization::Deny(
        "The user denied this operation.".to_string(),
    ));
    let error = call(&fake, "list_hosts", json!({}))
        .await
        .expect_err("denial is a tool error");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user denied this operation.".to_string())
    );
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.authorization, AuditAuthorization::Denied);
    assert_eq!(record.result, AuditResult::Denied);
    assert_eq!(
        record.deny_reason.as_deref(),
        Some("The user denied this operation.")
    );
    assert_eq!(
        record.error_text.as_deref(),
        Some("The user denied this operation.")
    );
}

#[tokio::test]
async fn approval_timeout_records_timed_out_audit_result() {
    let fake = basic_fake();
    fake.set_authorization(Authorization::TimedOut(
        "The user did not confirm before the timeout.".to_string(),
    ));
    let error = call(&fake, "list_hosts", json!({}))
        .await
        .expect_err("timeout is a tool error");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user did not confirm before the timeout.".to_string())
    );
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.authorization, AuditAuthorization::TimedOut);
    assert_eq!(record.result, AuditResult::TimedOut);
    assert_eq!(
        record.error_text.as_deref(),
        Some("The user did not confirm before the timeout.")
    );
}

#[tokio::test]
async fn authorization_deny_and_needs_confirm_become_tool_errors() {
    let fake = basic_fake();
    fake.set_authorization(Authorization::Deny(
        "The user declined this operation.".to_string(),
    ));
    let error = call(&fake, "list_hosts", json!({}))
        .await
        .expect_err("deny should fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user declined this operation.".to_string())
    );
    fake.set_authorization(Authorization::NeedsConfirm(
        "The user must confirm this in the application.".to_string(),
    ));
    let error = call(&fake, "list_hosts", json!({}))
        .await
        .expect_err("needs-confirm should fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user must confirm this in the application.".to_string())
    );
    let calls = fake.authorize_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].tool_name, "list_hosts");
    assert_eq!(calls[0].tool_class, ToolClass::Inventory);
}

#[tokio::test]
async fn get_host_returns_detail_and_authorizes_with_host_id() {
    let fake = basic_fake();
    fake.add_host_detail(HostDetail {
        summary: test_host("host-2", "staging-web", McpAccessLevel::ReadOnly),
        last_connected_at: Some(1_700_000_000),
        monitoring_available: true,
    });
    let result = call(&fake, "get_host", json!({ "host": "staging-web" }))
        .await
        .expect("get_host succeeds");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["id"], "host-2");
    assert_eq!(structured["name"], "staging-web");
    assert_eq!(structured["last_connected_at"], 1_700_000_000);
    assert_eq!(structured["monitoring_available"], true);
    let calls = fake.authorize_calls();
    assert_eq!(calls[0].host_id.as_deref(), Some("host-2"));
    assert_eq!(calls[0].host_name.as_deref(), Some("staging-web"));
}

#[tokio::test]
async fn run_command_maps_exec_outcome_and_validates_defaults() {
    let fake = basic_fake();
    fake.set_exec_outcome(ExecOutcome {
        exit_status: Some(7),
        signal: None,
        timed_out: false,
        stdout: "hello stdout\n".to_string(),
        stderr: "hello stderr\n".to_string(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 42,
    });
    let result = call(
        &fake,
        "run_command",
        json!({ "host": "prod-web-1", "command": "uptime" }),
    )
    .await
    .expect("run_command succeeds");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["host"]["id"], "host-1");
    assert_eq!(structured["host"]["name"], "prod-web-1");
    assert_eq!(structured["exit_status"], 7);
    assert_eq!(structured["stdout"], "hello stdout\n");
    assert_eq!(structured["stderr"], "hello stderr\n");
    assert_eq!(structured["duration_ms"], 42);
    assert!(result.content[0].text.contains("hello stdout"));
    let requests = fake.run_command_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].host_id, "host-1");
    assert_eq!(requests[0].timeout_secs, Some(60));
    assert_eq!(requests[0].max_output_bytes, Some(65_536));
    fake.set_exec_error(Some("backend failure".to_string()));
    let error = call(
        &fake,
        "run_command",
        json!({ "host": "prod-web-1", "command": "uptime" }),
    )
    .await
    .expect_err("backend error should fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("backend failure".to_string())
    );
}

#[tokio::test]
async fn read_session_and_sftp_and_metrics_and_tunnels_and_context_work() {
    let fake = basic_fake();
    fake.set_session_text(super::sessions::SessionText {
        session_id: "tab-1".to_string(),
        mode: super::sessions::ReadSessionMode::Tail,
        fell_back_to_screen: false,
        text: "last lines".to_string(),
    });
    let session = call(&fake, "read_session", json!({ "session": "tab-1" }))
        .await
        .expect("read_session succeeds");
    assert_eq!(
        session.structured_content.expect("structured")["text"],
        "last lines"
    );
    fake.set_sessions(vec![super::sessions::SessionSummary {
        id: "tab-1".to_string(),
        title: "shell".to_string(),
        kind: "ssh".to_string(),
        ..super::sessions::SessionSummary::default()
    }]);
    let sessions = call(&fake, "list_sessions", json!({}))
        .await
        .expect("list_sessions succeeds");
    assert_eq!(
        sessions.structured_content.expect("structured")["sessions"][0]["id"],
        "tab-1"
    );
    fake.set_sftp_list_result(super::sftp::SftpListResult {
        path: "/etc".to_string(),
        entries: vec![super::sftp::SftpEntry {
            name: "hosts".to_string(),
            kind: super::sftp::SftpEntryKind::File,
            size: 12,
            permissions: Some("-rw-r--r--".to_string()),
            modified_at: Some(1),
            symlink_target: None,
        }],
        truncated: false,
    });
    let listed = call(
        &fake,
        "sftp_list",
        json!({ "host": "host-1", "path": "/etc" }),
    )
    .await
    .expect("sftp_list succeeds");
    assert_eq!(
        listed.structured_content.expect("structured")["entries"][0]["name"],
        "hosts"
    );
    fake.set_sftp_stat_result(super::sftp::SftpStatResult {
        path: "/etc/hosts".to_string(),
        exists: true,
        kind: Some(super::sftp::SftpEntryKind::File),
        size: Some(19),
        permissions: Some("-rw-r--r--".to_string()),
        modified_at: Some(1),
        symlink_target: None,
    });
    let stat = call(
        &fake,
        "sftp_stat",
        json!({ "host": "host-1", "path": "/etc/hosts" }),
    )
    .await
    .expect("sftp_stat succeeds");
    assert_eq!(stat.structured_content.expect("structured")["exists"], true);
    fake.set_sftp_read_result(super::sftp::SftpReadResult {
        path: "/etc/hosts".to_string(),
        offset: 0,
        text: "127.0.0.1 localhost".to_string(),
        bytes_read: 19,
        truncated: false,
    });
    let read = call(
        &fake,
        "sftp_read",
        json!({ "host": "host-1", "path": "/etc/hosts" }),
    )
    .await
    .expect("sftp_read succeeds");
    assert_eq!(
        read.structured_content.expect("structured")["text"],
        "127.0.0.1 localhost"
    );
    fake.set_metrics(super::metrics::HostMetrics {
        cpu: super::metrics::CpuMetrics {
            usage_percent: Some(12.5),
            cores: Some(4),
        },
        memory: super::metrics::MemoryMetrics {
            total_bytes: 1024,
            used_bytes: 512,
            available_bytes: 512,
        },
        ..super::metrics::HostMetrics::default()
    });
    let metrics = call(&fake, "host_metrics", json!({ "host": "host-1" }))
        .await
        .expect("host_metrics succeeds");
    assert_eq!(
        metrics.structured_content.expect("structured")["cpu"]["cores"],
        4
    );
    fake.set_tunnels(vec![super::tunnels::TunnelSummary {
        id: "tunnel-1".to_string(),
        name: "db".to_string(),
        kind: "local".to_string(),
        running: true,
        ..super::tunnels::TunnelSummary::default()
    }]);
    let tunnels = call(&fake, "list_tunnels", json!({}))
        .await
        .expect("list_tunnels succeeds");
    assert_eq!(
        tunnels.structured_content.expect("structured")["tunnels"][0]["id"],
        "tunnel-1"
    );
    fake.set_current_context(super::tunnels::CurrentContext {
        tab_valid: true,
        tab_id: Some("tab-1".to_string()),
        ..super::tunnels::CurrentContext::default()
    });
    let context = call(&fake, "current_context", json!({}))
        .await
        .expect("current_context succeeds");
    assert_eq!(
        context.structured_content.expect("structured")["tab_valid"],
        true
    );
}

#[tokio::test]
async fn run_command_emits_progress_notification_when_backend_reports_progress() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(initialize_request(1, "2025-06-18")).await;
    let init = conn.recv().await;
    assert_eq!(init["id"], 1);
    conn.send(call_request(
        2,
        "run_command",
        json!({ "host": "prod-web-1", "command": "echo hi" }),
        Some(json!({ "progressToken": "tok-1" })),
    ))
    .await;
    let progress = conn.recv().await;
    assert_eq!(progress["method"], "notifications/progress");
    assert_eq!(progress["params"]["progressToken"], "tok-1");
    assert_eq!(progress["params"]["progress"], 1.0);
    let response = conn.recv().await;
    assert_eq!(response["id"], 2);
    assert_eq!(
        response["result"]["structuredContent"]["host"]["id"],
        "host-1"
    );
    assert_eq!(response["result"]["structuredContent"]["exit_status"], 0);
    conn.finish().await.expect("server finishes cleanly");
}
