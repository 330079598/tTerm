use super::sessions::{
    SESSION_WRITE_CHANGED_MESSAGE, SESSION_WRITE_SSH_ONLY_MESSAGE, unavailable_session_message,
};
use serde_json::{Value, json};
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::audit::build_record;
use tterm_core::mcp::audit::{AuditAuthorization, AuditResult, output_sha256};
use tterm_core::mcp::host_view::allowed_tools;
use tterm_core::mcp::{
    ALL_TOOL_NAMES, CapabilityToggles, JOB_TOOL_NAMES, McpAccessLevel, SFTP_WRITE_TOOL_NAMES,
    TUNNEL_WRITE_TOOL_NAMES, ToolClass, UI_HANDOFF_TOOL_NAMES,
};
use tterm_core::mcp_sftp::write_types::SftpWriteBaseline;
use tterm_core::remote_exec::ExecOutcome;

use super::hosts::HostDetail;
use super::registry::{static_tool_specs, tool_class, visible_tool_specs};
use super::{ToolCallError, ToolCallResult, dispatch_tool};
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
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
        None,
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
fn static_specs_match_every_tool_name_and_have_schemas() {
    let specs = static_tool_specs();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name).collect();
    assert_eq!(names, ALL_TOOL_NAMES.to_vec());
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
    for name in SFTP_WRITE_TOOL_NAMES
        .iter()
        .chain(TUNNEL_WRITE_TOOL_NAMES.iter())
    {
        let spec = specs
            .iter()
            .find(|spec| spec.name == *name)
            .unwrap_or_else(|| panic!("{name} spec"));
        assert_eq!(spec.class, ToolClass::Write);
        assert!(spec.host_scoped);
        assert!(!spec.annotations.read_only_hint);
        assert!(spec.annotations.open_world_hint);
    }
    let sftp_write = specs
        .iter()
        .find(|spec| spec.name == "sftp_write")
        .expect("sftp_write spec");
    assert!(sftp_write.description.contains("5 MiB"));
    assert!(sftp_write.description.contains("Symlinks are refused"));
}

#[test]
fn visible_specs_keep_inventory_tools_when_all_hosts_are_hidden() {
    let context = ToolsContext {
        capabilities: CapabilityToggles::default(),
        allowed_host_tools: Vec::new(),
        local_transfers_enabled: true,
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
            "current_context",
            "list_snippets",
            "search_session_logs"
        ]
    );
    let disabled = ToolsContext {
        capabilities: CapabilityToggles {
            sftp: false,
            tunnels: false,
            ..CapabilityToggles::default()
        },
        allowed_host_tools: vec!["run_command".to_string(), "sftp_list".to_string()],
        local_transfers_enabled: true,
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

#[test]
fn write_tools_are_hidden_for_read_only_hosts_and_when_sftp_is_off() {
    let capabilities = CapabilityToggles::default();
    let read_only = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::ReadOnly, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&read_only)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for write_tool in SFTP_WRITE_TOOL_NAMES {
        assert!(
            !names.contains(&write_tool),
            "{write_tool} leaked for read-only"
        );
    }
    assert!(names.contains(&"sftp_read"));

    let confirm = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&confirm)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for write_tool in SFTP_WRITE_TOOL_NAMES {
        assert!(
            names.contains(&write_tool),
            "{write_tool} missing for confirm"
        );
    }

    let sftp_off = CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    };
    let off = ToolsContext {
        capabilities: sftp_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &sftp_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&off)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for write_tool in SFTP_WRITE_TOOL_NAMES {
        assert!(
            !names.contains(&write_tool),
            "{write_tool} leaked when sftp off"
        );
    }
}

#[tokio::test]
async fn sftp_write_validates_arguments_before_resolving_a_host() {
    let fake = basic_fake();
    assert_invalid_params(
        call(
            &fake,
            "sftp_write",
            json!({ "host": "host-1", "path": "/a.txt" }),
        )
        .await,
        "content",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_write",
            json!({ "host": "host-1", "path": "/a.bin", "content": "bad\0text" }),
        )
        .await,
        "binary",
    );
    let huge = "x".repeat(5 * 1024 * 1024 + 1);
    assert_invalid_params(
        call(
            &fake,
            "sftp_write",
            json!({ "host": "host-1", "path": "/a.txt", "content": huge }),
        )
        .await,
        "content",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_write",
            json!({
                "host": "host-1",
                "path": "/a.txt",
                "content": "ok",
                "expected_mtime": -1
            }),
        )
        .await,
        "expected_mtime",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_write",
            json!({
                "host": "host-1",
                "path": "/a.txt",
                "content": "ok",
                "create_only": "yes"
            }),
        )
        .await,
        "create_only",
    );
    assert_invalid_params(
        call(&fake, "sftp_mkdir", json!({ "host": "host-1" })).await,
        "path",
    );
    assert_invalid_params(
        call(&fake, "sftp_remove", json!({ "host": "host-1" })).await,
        "path",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_rename",
            json!({ "host": "host-1", "source": "/a" }),
        )
        .await,
        "destination",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_rename",
            json!({ "host": "host-1", "destination": "/b" }),
        )
        .await,
        "source",
    );
}

#[tokio::test]
async fn sftp_write_attaches_a_preview_and_hashes_the_body_in_the_audit_summary() {
    let fake = basic_fake();
    let body = "server { listen 80; }\n# TOP-SECRET-BODY\n";
    fake.set_sftp_prepare_write_result(super::sftp_write::SftpPrepareWriteResult {
        path: "/etc/nginx.conf".to_string(),
        baseline: SftpWriteBaseline {
            exists: true,
            size: 9,
            modified_at: Some(1_700_000_000),
        },
        previous_text: Some("old file\n".to_string()),
    });
    fake.set_sftp_write_result(super::sftp_write::SftpWriteResult {
        path: "/etc/nginx.conf".to_string(),
        bytes_written: body.len() as u64,
        created: false,
        size: body.len() as u64,
        modified_at: Some(1_700_000_100),
    });
    let result = call(
        &fake,
        "sftp_write",
        json!({
            "host": "host-1",
            "path": "/etc/nginx.conf",
            "content": body,
            "expected_mtime": 1_700_000_000
        }),
    )
    .await
    .expect("sftp_write succeeds");
    assert!(!result.is_error);
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["path"], "/etc/nginx.conf");
    assert_eq!(structured["created"], false);
    assert_eq!(structured["bytes_written"], body.len());
    assert!(result.content[0].text.contains("Wrote"));
    assert!(!result.content[0].text.contains("TOP-SECRET-BODY"));

    let calls = fake.authorize_calls();
    let call = calls.last().expect("authorization context");
    assert_eq!(call.tool_name, "sftp_write");
    assert_eq!(call.tool_class, ToolClass::Write);
    let preview = call.write_preview.as_ref().expect("write preview");
    assert_eq!(preview.path, "/etc/nginx.conf");
    assert_eq!(preview.content_bytes, body.len() as u64);
    assert!(!preview.is_new);
    assert_eq!(preview.previous_text.as_deref(), Some("old file\n"));
    assert_eq!(preview.new_text, body);
    assert!(call.arguments.get("write_preview").is_none());
    assert_eq!(call.arguments["content"], body);

    let prepared = fake.sftp_prepare_write_requests();
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].host_id, "host-1");
    assert_eq!(prepared[0].path, "/etc/nginx.conf");
    assert_eq!(prepared[0].expected_mtime, Some(1_700_000_000));
    let requests = fake.sftp_write_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].content, body);
    assert_eq!(requests[0].baseline.size, 9);

    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.tool, "sftp_write");
    let serialized = serde_json::to_string(&record.arguments).expect("serialize arguments");
    assert!(!serialized.contains("TOP-SECRET-BODY"), "{serialized}");
    assert_eq!(
        record.arguments["content_bytes"],
        serde_json::json!(body.len() as u64)
    );
    assert!(record.arguments["content_sha256"].is_string());
    let persisted = build_record(record, 0);
    assert!(persisted.argument_summary.contains("/etc/nginx.conf"));
    assert!(
        persisted
            .argument_summary
            .contains(&format!("{} bytes", body.len()))
    );
    assert!(!persisted.argument_summary.contains("TOP-SECRET-BODY"));
}

#[tokio::test]
async fn sftp_write_new_file_preview_is_marked_new_and_backend_errors_surface() {
    let fake = basic_fake();
    fake.set_sftp_prepare_write_result(super::sftp_write::SftpPrepareWriteResult {
        path: "/new.txt".to_string(),
        baseline: SftpWriteBaseline {
            exists: false,
            size: 0,
            modified_at: None,
        },
        previous_text: None,
    });
    let result = call(
        &fake,
        "sftp_write",
        json!({
            "host": "host-1",
            "path": "/new.txt",
            "content": "hello\n",
            "create_only": true
        }),
    )
    .await
    .expect("sftp_write succeeds");
    assert_eq!(
        result.structured_content.expect("structured")["created"],
        true
    );
    let auth_call = fake.authorize_calls().pop().expect("authorization context");
    let preview = auth_call.write_preview.expect("preview");
    assert!(preview.is_new);
    assert!(preview.previous_text.is_none());

    fake.set_sftp_write_error(Some("The remote file changed.".to_string()));
    let error = call(
        &fake,
        "sftp_write",
        json!({ "host": "host-1", "path": "/new.txt", "content": "again" }),
    )
    .await
    .expect_err("backend error surfaces");
    assert_eq!(
        error,
        ToolCallError::ToolError("The remote file changed.".to_string())
    );
}

#[tokio::test]
async fn sftp_transfer_tools_validate_arguments_before_resolving_a_host() {
    let fake = basic_fake();
    assert_invalid_params(
        call(
            &fake,
            "sftp_download",
            json!({ "host": "host-1", "local_path": "/tmp/app.bin" }),
        )
        .await,
        "remote_path",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_download",
            json!({ "host": "host-1", "remote_path": "/srv/app.bin", "local_path": "  " }),
        )
        .await,
        "local_path",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_download",
            json!({
                "host": "host-1",
                "remote_path": "/srv/app.bin",
                "local_path": "/tmp/app.bin",
                "overwrite": "yes"
            }),
        )
        .await,
        "overwrite",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_download",
            json!({ "host": "", "remote_path": "/srv/app.bin", "local_path": "/tmp/app.bin" }),
        )
        .await,
        "host",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_upload",
            json!({ "host": "host-1", "remote_path": "/srv/app.bin" }),
        )
        .await,
        "local_path",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_upload",
            json!({ "host": "host-1", "local_path": "/tmp/app.bin" }),
        )
        .await,
        "remote_path",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_upload",
            json!({
                "host": "host-1",
                "local_path": "/tmp/app.bin",
                "remote_path": "/srv/app.bin",
                "overwrite": 1
            }),
        )
        .await,
        "overwrite",
    );
    assert_invalid_params(
        call(
            &fake,
            "sftp_upload",
            json!({ "host": "host-1", "local_path": " ", "remote_path": "/srv/app.bin" }),
        )
        .await,
        "local_path",
    );
    assert!(fake.sftp_prepare_download_requests().is_empty());
    assert!(fake.sftp_prepare_upload_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());
}

#[tokio::test]
async fn sftp_download_prepares_authorizes_commits_and_audits_the_transfer() {
    let fake = basic_fake();
    let host = super::HostRef {
        id: "host-1".to_string(),
        name: "prod-web-1".to_string(),
    };
    fake.set_sftp_prepare_download_result(super::sftp_transfer::SftpDownloadPrepareResult {
        host: host.clone(),
        remote_path: "/srv/app.bin".to_string(),
        local_path: "/tmp/app.bin".to_string(),
        size_bytes: 4096,
        remote_modified_at: Some(1_700_000_000),
        local_exists: true,
        local_size: Some(123),
    });
    fake.set_sftp_download_result(super::sftp_transfer::SftpDownloadResult {
        host,
        remote_path: "/srv/app.bin".to_string(),
        local_path: "/tmp/app.bin".to_string(),
        bytes_transferred: 4096,
        sha256: "deadbeef".to_string(),
        overwritten: true,
    });
    let result = call(
        &fake,
        "sftp_download",
        json!({
            "host": "host-1",
            "remote_path": "/srv/app.bin",
            "local_path": "/tmp/app.bin",
            "overwrite": true
        }),
    )
    .await
    .expect("sftp_download succeeds");
    assert!(!result.is_error);
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["host"]["name"], "prod-web-1");
    assert_eq!(structured["remote_path"], "/srv/app.bin");
    assert_eq!(structured["local_path"], "/tmp/app.bin");
    assert_eq!(structured["bytes_transferred"], 4096);
    assert_eq!(structured["sha256"], "deadbeef");
    assert_eq!(structured["overwritten"], true);
    assert!(result.content[0].text.contains("Downloaded 4096 bytes"));

    let calls = fake.authorize_calls();
    let call = calls.last().expect("authorization context");
    assert_eq!(call.tool_name, "sftp_download");
    assert_eq!(call.tool_class, ToolClass::Write);
    assert!(call.write_preview.is_none());
    assert!(call.session_preview.is_none());
    let preview = call.transfer_preview.as_ref().expect("transfer preview");
    assert_eq!(
        preview.direction,
        tterm_core::mcp::SftpTransferDirection::Download
    );
    assert_eq!(preview.remote_path, "/srv/app.bin");
    assert_eq!(preview.local_path, "/tmp/app.bin");
    assert_eq!(preview.size_bytes, 4096);
    assert!(preview.destination_exists);
    assert!(preview.overwrite);
    assert!(call.arguments.get("transfer_preview").is_none());

    let prepared = fake.sftp_prepare_download_requests();
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].host, "host-1");
    assert_eq!(prepared[0].remote_path, "/srv/app.bin");
    assert_eq!(prepared[0].local_path, "/tmp/app.bin");
    assert!(prepared[0].overwrite);
    let committed = fake.sftp_download_requests();
    assert_eq!(committed.len(), 1);
    let mut expected = prepared[0].clone();
    expected.baseline = Some(tterm_core::mcp_sftp::transfer::SftpTransferBaseline {
        exists: true,
        size: Some(4096),
        modified_at: Some(1_700_000_000),
        local_size: Some(123),
    });
    assert_eq!(committed[0], expected);

    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.tool, "sftp_download");
    assert_eq!(record.authorization, AuditAuthorization::Allowed);
    assert_eq!(record.result, AuditResult::Success);
    assert_eq!(record.arguments["remote_path"], "/srv/app.bin");
    assert_eq!(record.arguments["local_path"], "/tmp/app.bin");
    assert!(record.arguments.get("transfer_preview").is_none());
    assert!(
        record
            .output_text
            .as_deref()
            .is_some_and(|text| text.contains("4096"))
    );
    let persisted = build_record(record, 0);
    assert!(persisted.argument_summary.contains("/tmp/app.bin"));
}

#[tokio::test]
async fn sftp_upload_prepares_authorizes_commits_and_audits_the_transfer() {
    let fake = basic_fake();
    let host = super::HostRef {
        id: "host-1".to_string(),
        name: "prod-web-1".to_string(),
    };
    fake.set_sftp_prepare_upload_result(super::sftp_transfer::SftpUploadPrepareResult {
        remote_size: Some(42),
        host: host.clone(),
        local_path: "/tmp/report.txt".to_string(),
        remote_path: "/srv/report.txt".to_string(),
        size_bytes: 128,
        remote_exists: true,
        remote_modified_at: Some(1_700_000_100),
    });
    fake.set_sftp_upload_result(super::sftp_transfer::SftpUploadResult {
        host,
        local_path: "/tmp/report.txt".to_string(),
        remote_path: "/srv/report.txt".to_string(),
        bytes_transferred: 128,
        sha256: "cafebabe".to_string(),
        overwritten: true,
        modified_at: Some(1_700_000_200),
    });
    let result = call(
        &fake,
        "sftp_upload",
        json!({
            "host": "host-1",
            "local_path": "/tmp/report.txt",
            "remote_path": "/srv/report.txt",
            "overwrite": true
        }),
    )
    .await
    .expect("sftp_upload succeeds");
    assert!(!result.is_error);
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["host"]["id"], "host-1");
    assert_eq!(structured["local_path"], "/tmp/report.txt");
    assert_eq!(structured["remote_path"], "/srv/report.txt");
    assert_eq!(structured["bytes_transferred"], 128);
    assert_eq!(structured["sha256"], "cafebabe");
    assert_eq!(structured["overwritten"], true);
    assert_eq!(structured["modified_at"], 1_700_000_200);
    assert!(result.content[0].text.contains("Uploaded 128 bytes"));

    let calls = fake.authorize_calls();
    let call = calls.last().expect("authorization context");
    assert_eq!(call.tool_name, "sftp_upload");
    assert_eq!(call.tool_class, ToolClass::Write);
    let preview = call.transfer_preview.as_ref().expect("transfer preview");
    assert_eq!(
        preview.direction,
        tterm_core::mcp::SftpTransferDirection::Upload
    );
    assert_eq!(preview.remote_path, "/srv/report.txt");
    assert_eq!(preview.local_path, "/tmp/report.txt");
    assert_eq!(preview.size_bytes, 128);
    assert!(preview.destination_exists);
    assert!(preview.overwrite);

    let prepared = fake.sftp_prepare_upload_requests();
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].host, "host-1");
    assert_eq!(prepared[0].local_path, "/tmp/report.txt");
    assert_eq!(prepared[0].remote_path, "/srv/report.txt");
    assert!(prepared[0].overwrite);
    let committed = fake.sftp_upload_requests();
    assert_eq!(committed.len(), 1);
    let mut expected = prepared[0].clone();
    expected.baseline = Some(tterm_core::mcp_sftp::transfer::SftpTransferBaseline {
        exists: true,
        size: Some(42),
        local_size: Some(128),
        modified_at: Some(1_700_000_100),
    });
    assert_eq!(committed[0], expected);

    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.tool, "sftp_upload");
    assert_eq!(record.authorization, AuditAuthorization::Allowed);
    assert_eq!(record.result, AuditResult::Success);
    assert_eq!(record.arguments["local_path"], "/tmp/report.txt");
    assert_eq!(record.arguments["remote_path"], "/srv/report.txt");
    assert!(record.arguments.get("transfer_preview").is_none());
}

#[tokio::test]
async fn sftp_transfer_denial_cancellation_and_prepare_failure_never_commit() {
    let args = json!({
        "host": "host-1",
        "remote_path": "/srv/app.bin",
        "local_path": "/tmp/app.bin"
    });
    let fake = basic_fake();
    fake.set_authorization(Authorization::Deny(
        "The user denied this operation.".to_string(),
    ));
    let error = call(&fake, "sftp_download", args.clone())
        .await
        .expect_err("denied download fails");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user denied this operation.".to_string())
    );
    assert_eq!(fake.sftp_prepare_download_requests().len(), 1);
    assert!(fake.sftp_download_requests().is_empty());
    let record = fake.audit_records().pop().expect("audit record");
    assert_eq!(record.authorization, AuditAuthorization::Denied);
    assert_eq!(record.result, AuditResult::Denied);

    let fake = basic_fake();
    fake.set_sftp_prepare_download_error(Some(
        "Remote file '/srv/app.bin' does not exist.".to_string(),
    ));
    let error = call(&fake, "sftp_download", args.clone())
        .await
        .expect_err("prepare failure stops download");
    assert_eq!(
        error,
        ToolCallError::ToolError("Remote file '/srv/app.bin' does not exist.".to_string())
    );
    assert_eq!(fake.sftp_prepare_download_requests().len(), 1);
    assert!(fake.sftp_download_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());

    let upload_args = json!({
        "host": "host-1",
        "local_path": "/tmp/app.bin",
        "remote_path": "/srv/app.bin"
    });
    fake.set_sftp_prepare_upload_error(Some(
        "The local source file '/tmp/app.bin' does not exist.".to_string(),
    ));
    let error = call(&fake, "sftp_upload", upload_args.clone())
        .await
        .expect_err("prepare failure stops upload");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "The local source file '/tmp/app.bin' does not exist.".to_string()
        )
    );
    assert_eq!(fake.sftp_prepare_upload_requests().len(), 1);
    assert!(fake.sftp_upload_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());

    let fake = basic_fake();
    let cancel = CancelToken::new();
    cancel.cancel();
    let connection = ConnectionInfo::default();
    let error = dispatch_tool(
        &fake,
        &connection,
        "sftp_upload",
        Some(upload_args),
        cancel,
        ProgressReporter::disabled(),
        None,
    )
    .await
    .expect_err("cancelled upload fails");
    assert_eq!(
        error,
        ToolCallError::ToolError("The operation was cancelled.".to_string())
    );
    assert!(fake.sftp_prepare_upload_requests().is_empty());
    assert!(fake.sftp_upload_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());
}

#[tokio::test]
async fn sftp_transfer_commit_errors_surface_after_authorization() {
    let fake = basic_fake();
    fake.set_sftp_download_error(Some("The download failed.".to_string()));
    let error = call(
        &fake,
        "sftp_download",
        json!({
            "host": "host-1",
            "remote_path": "/srv/app.bin",
            "local_path": "/tmp/app.bin"
        }),
    )
    .await
    .expect_err("download error surfaces");
    assert_eq!(
        error,
        ToolCallError::ToolError("The download failed.".to_string())
    );
    assert_eq!(fake.sftp_prepare_download_requests().len(), 1);
    assert_eq!(fake.sftp_download_requests().len(), 1);
    let record = fake.audit_records().pop().expect("audit record");
    assert_eq!(record.authorization, AuditAuthorization::Allowed);
    assert_eq!(record.result, AuditResult::Failure);
    assert_eq!(record.error_text.as_deref(), Some("The download failed."));

    let fake = basic_fake();
    fake.set_sftp_upload_error(Some("The upload failed.".to_string()));
    let error = call(
        &fake,
        "sftp_upload",
        json!({
            "host": "host-1",
            "local_path": "/tmp/app.bin",
            "remote_path": "/srv/app.bin"
        }),
    )
    .await
    .expect_err("upload error surfaces");
    assert_eq!(
        error,
        ToolCallError::ToolError("The upload failed.".to_string())
    );
    assert_eq!(fake.sftp_prepare_upload_requests().len(), 1);
    assert_eq!(fake.sftp_upload_requests().len(), 1);
}

#[tokio::test]
async fn sftp_transfer_tools_refuse_hidden_hosts_without_preparing_or_committing() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    for (tool, arguments) in [
        (
            "sftp_download",
            json!({
                "host": "secret",
                "remote_path": "/srv/app.bin",
                "local_path": "/tmp/app.bin"
            }),
        ),
        (
            "sftp_upload",
            json!({
                "host": "secret",
                "local_path": "/tmp/app.bin",
                "remote_path": "/srv/app.bin"
            }),
        ),
    ] {
        let error = call(&fake, tool, arguments)
            .await
            .expect_err("hidden host is refused");
        assert_eq!(
            error,
            ToolCallError::ToolError(
                "No available host is named \"secret\". Use list_hosts to see the granted hosts."
                    .to_string()
            ),
            "{tool}"
        );
    }
    assert!(fake.sftp_prepare_download_requests().is_empty());
    assert!(fake.sftp_download_requests().is_empty());
    assert!(fake.sftp_prepare_upload_requests().is_empty());
    assert!(fake.sftp_upload_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());
}

#[tokio::test]
async fn mkdir_remove_and_rename_call_the_write_backend_and_return_text() {
    let fake = basic_fake();
    fake.set_sftp_mkdir_result(super::sftp_write::SftpMkdirResult {
        path: "/new".to_string(),
    });
    fake.set_sftp_remove_result(super::sftp_write::SftpRemoveResult {
        path: "/old".to_string(),
    });
    fake.set_sftp_rename_result(super::sftp_write::SftpRenameResult {
        source: "/b".to_string(),
        destination: "/a".to_string(),
    });
    let mkdir = call(
        &fake,
        "sftp_mkdir",
        json!({ "host": "host-1", "path": "/new" }),
    )
    .await
    .expect("mkdir");
    assert_eq!(
        mkdir.structured_content.expect("structured")["path"],
        "/new"
    );
    assert!(mkdir.content[0].text.contains("Created directory"));
    let remove = call(
        &fake,
        "sftp_remove",
        json!({ "host": "host-1", "path": "/old" }),
    )
    .await
    .expect("remove");
    assert_eq!(
        remove.structured_content.expect("structured")["path"],
        "/old"
    );
    assert!(remove.content[0].text.contains("Removed"));
    let rename = call(
        &fake,
        "sftp_rename",
        json!({ "host": "host-1", "source": "/a", "destination": "/b" }),
    )
    .await
    .expect("rename");
    let structured = rename.structured_content.expect("structured");
    assert_eq!(structured["source"], "/b");
    assert_eq!(structured["destination"], "/a");
    assert!(rename.content[0].text.contains("Renamed /b to /a"));
    assert_eq!(fake.sftp_mkdir_requests()[0].path, "/new");
    assert_eq!(fake.sftp_remove_requests()[0].path, "/old");
    assert_eq!(fake.sftp_rename_requests()[0].source, "/a");
    assert_eq!(fake.sftp_rename_requests()[0].destination, "/b");
    let calls = fake.authorize_calls();
    assert_eq!(calls.len(), 3);
    for call in calls {
        assert_eq!(call.tool_class, ToolClass::Write);
        assert!(call.write_preview.is_none());
    }
}

fn tunnel_summary(id: &str, host_id: Option<&str>, running: bool) -> super::tunnels::TunnelSummary {
    super::tunnels::TunnelSummary {
        id: id.to_string(),
        name: "db".to_string(),
        kind: "local".to_string(),
        running,
        bind_address: Some("127.0.0.1".to_string()),
        bind_port: Some(5432),
        target_host: Some("db.internal".to_string()),
        target_port: Some(5432),
        host_id: host_id.map(str::to_string),
        bytes_in: Some(1),
        bytes_out: Some(2),
    }
}

#[tokio::test]
async fn tunnel_start_and_stop_change_the_listed_state_and_are_idempotent() {
    let fake = basic_fake();
    fake.set_tunnels(vec![tunnel_summary("tunnel-1", Some("host-1"), false)]);
    let started = call(&fake, "start_tunnel", json!({ "id": "tunnel-1" }))
        .await
        .expect("start succeeds");
    let structured = started.structured_content.expect("structured");
    assert_eq!(structured["running"], true);
    assert_eq!(structured["id"], "tunnel-1");
    assert!(started.content[0].text.contains("running"));
    let listed = call(&fake, "list_tunnels", json!({})).await.expect("list");
    assert_eq!(
        listed.structured_content.expect("structured")["tunnels"][0]["running"],
        true
    );

    let again = call(&fake, "start_tunnel", json!({ "id": "tunnel-1" }))
        .await
        .expect("starting an already running tunnel succeeds");
    assert_eq!(
        again.structured_content.expect("structured")["running"],
        true
    );

    let stopped = call(&fake, "stop_tunnel", json!({ "id": "tunnel-1" }))
        .await
        .expect("stop succeeds");
    assert_eq!(
        stopped.structured_content.expect("structured")["running"],
        false
    );
    assert!(stopped.content[0].text.contains("stopped"));
    let listed = call(&fake, "list_tunnels", json!({})).await.expect("list");
    assert_eq!(
        listed.structured_content.expect("structured")["tunnels"][0]["running"],
        false
    );

    let again = call(&fake, "stop_tunnel", json!({ "id": "tunnel-1" }))
        .await
        .expect("stopping an already stopped tunnel succeeds");
    assert_eq!(
        again.structured_content.expect("structured")["running"],
        false
    );
}

#[tokio::test]
async fn tunnel_tools_resolve_visibility_and_authorize_with_the_rules_host() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    fake.set_tunnels(vec![
        tunnel_summary("visible", Some("host-1"), false),
        tunnel_summary("hidden", Some("host-hidden"), false),
        tunnel_summary("hostless", None, false),
    ]);
    let error = call(&fake, "start_tunnel", json!({ "id": "hidden" }))
        .await
        .expect_err("hidden host rule must fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("Tunnel not found".to_string())
    );
    let error = call(&fake, "stop_tunnel", json!({ "id": "hostless" }))
        .await
        .expect_err("rule without host must fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("Tunnel not found".to_string())
    );
    let error = call(&fake, "start_tunnel", json!({ "id": "missing" }))
        .await
        .expect_err("missing rule must fail");
    assert_eq!(
        error,
        ToolCallError::ToolError("Tunnel not found".to_string())
    );
    assert!(fake.authorize_calls().is_empty());

    call(&fake, "start_tunnel", json!({ "id": "visible" }))
        .await
        .expect("start succeeds");
    call(&fake, "stop_tunnel", json!({ "id": "visible" }))
        .await
        .expect("stop succeeds");
    let calls = fake.authorize_calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].tool_name, "start_tunnel");
    assert_eq!(calls[0].tool_class, ToolClass::Write);
    assert_eq!(calls[0].host_id.as_deref(), Some("host-1"));
    assert_eq!(calls[0].host_name.as_deref(), Some("prod-web-1"));
    assert_eq!(calls[0].arguments["id"], "visible");
    assert_eq!(calls[1].tool_name, "stop_tunnel");
    assert_eq!(calls[1].host_id.as_deref(), Some("host-1"));
}

#[tokio::test]
async fn tunnel_tools_validate_their_id_argument() {
    let fake = basic_fake();
    assert_invalid_params(call(&fake, "start_tunnel", json!({})).await, "id");
    assert_invalid_params(
        call(&fake, "start_tunnel", json!({ "id": "   " })).await,
        "id",
    );
    assert_invalid_params(call(&fake, "stop_tunnel", json!({ "id": "" })).await, "id");
    assert_invalid_params(call(&fake, "stop_tunnel", json!({ "id": 7 })).await, "id");
}

#[test]
fn tunnel_write_tools_are_hidden_for_read_only_hosts_and_when_tunnels_are_off() {
    let capabilities = CapabilityToggles::default();
    let read_only = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::ReadOnly, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&read_only)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for tunnel_tool in TUNNEL_WRITE_TOOL_NAMES {
        assert!(
            !names.contains(&tunnel_tool),
            "{tunnel_tool} leaked for read-only"
        );
    }
    let tunnels_off = CapabilityToggles {
        tunnels: false,
        ..CapabilityToggles::default()
    };
    let off = ToolsContext {
        capabilities: tunnels_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &tunnels_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&off)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for tunnel_tool in TUNNEL_WRITE_TOOL_NAMES {
        assert!(
            !names.contains(&tunnel_tool),
            "{tunnel_tool} leaked when tunnels off"
        );
    }
    assert!(!names.contains(&"list_tunnels"));
}

#[test]
fn ui_handoff_tools_are_advertised_and_hidden_by_toggle_or_hidden_hosts() {
    let capabilities = CapabilityToggles::default();
    let visible = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::ReadOnly, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&visible)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(names.contains(&tool), "{tool} missing for a visible host");
        let spec = static_tool_specs()
            .into_iter()
            .find(|spec| spec.name == tool)
            .expect("handoff spec");
        assert_eq!(spec.class, ToolClass::UiHandoff);
        assert!(spec.host_scoped);
    }
    let handoff_off = CapabilityToggles {
        ui_handoff: false,
        ..CapabilityToggles::default()
    };
    let off = ToolsContext {
        capabilities: handoff_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::ReadOnly, &handoff_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&off)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(!names.contains(&tool), "{tool} leaked with ui_handoff off");
    }
    let hidden = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::Hidden, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&hidden)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(!names.contains(&tool), "{tool} leaked with no visible host");
    }
}

#[tokio::test]
async fn hidden_host_opens_nothing_for_handoff_tools() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    for (tool, arguments) in [
        ("open_session", json!({ "host": "secret" })),
        (
            "stage_command",
            json!({ "host": "secret", "command": "uptime" }),
        ),
        ("open_sftp_path", json!({ "host": "secret", "path": "/" })),
        ("open_monitor", json!({ "host": "secret" })),
    ] {
        let error = call(&fake, tool, arguments).await.expect_err("hidden host");
        assert_eq!(
            error,
            ToolCallError::ToolError(
                "No available host is named \"secret\". Use list_hosts to see the granted hosts."
                    .to_string()
            ),
            "{tool}"
        );
    }
    assert!(fake.open_session_requests().is_empty());
    assert!(fake.stage_command_requests().is_empty());
    assert!(fake.open_sftp_path_requests().is_empty());
    assert!(fake.open_monitor_requests().is_empty());
}

#[tokio::test]
async fn handoff_tools_validate_their_arguments() {
    let fake = basic_fake();
    assert_invalid_params(call(&fake, "open_session", json!({})).await, "host");
    assert_invalid_params(call(&fake, "open_monitor", json!({})).await, "host");
    assert_invalid_params(
        call(&fake, "open_sftp_path", json!({ "path": "/" })).await,
        "host",
    );
    assert_invalid_params(
        call(
            &fake,
            "open_sftp_path",
            json!({ "host": "host-1", "path": "" }),
        )
        .await,
        "path",
    );
    assert_invalid_params(
        call(&fake, "stage_command", json!({ "host": "host-1" })).await,
        "command",
    );
    assert_invalid_params(
        call(
            &fake,
            "stage_command",
            json!({ "host": "host-1", "command": "   " }),
        )
        .await,
        "command",
    );
    assert_invalid_params(
        call(&fake, "stage_command", json!({ "command": "uptime" })).await,
        "host",
    );
    assert_invalid_params(
        call(
            &fake,
            "stage_command",
            json!({ "host": "host-1", "session": "tab-1", "command": "uptime" }),
        )
        .await,
        "session",
    );
    assert_invalid_params(call(&fake, "focus_session", json!({})).await, "session");
}

#[tokio::test]
async fn handoff_tools_call_the_backend_and_authorize_their_host() {
    let fake = basic_fake();
    fake.set_sessions(vec![super::sessions::SessionSummary {
        id: "tab-1".to_string(),
        title: "shell".to_string(),
        kind: "ssh".to_string(),
        host_id: Some("host-1".to_string()),
        ..super::sessions::SessionSummary::default()
    }]);
    let opened = call(&fake, "open_session", json!({ "host": "host-1" }))
        .await
        .expect("open_session succeeds");
    assert_eq!(
        opened.structured_content.expect("structured")["session_id"],
        "opened-session"
    );
    let staged = call(
        &fake,
        "stage_command",
        json!({ "host": "host-1", "command": "sudo systemctl restart app" }),
    )
    .await
    .expect("stage_command succeeds");
    let staged_content = staged.structured_content.expect("structured");
    assert_eq!(staged_content["staged"], true);
    assert_eq!(staged_content["session_id"], "tab-1");
    let sftp = call(
        &fake,
        "open_sftp_path",
        json!({ "host": "host-1", "path": "/etc/hosts" }),
    )
    .await
    .expect("open_sftp_path succeeds");
    assert_eq!(
        sftp.structured_content.expect("structured")["path"],
        "/etc/hosts"
    );
    let focused = call(&fake, "focus_session", json!({ "session": "tab-1" }))
        .await
        .expect("focus_session succeeds");
    assert_eq!(
        focused.structured_content.expect("structured")["session_id"],
        "tab-1"
    );
    let monitor = call(&fake, "open_monitor", json!({ "host": "host-1" }))
        .await
        .expect("open_monitor succeeds");
    assert_eq!(
        monitor.structured_content.expect("structured")["session_id"],
        "tab-1"
    );
    let calls = fake.authorize_calls();
    assert_eq!(calls.len(), 5);
    for call in &calls {
        assert_eq!(call.tool_class, ToolClass::UiHandoff);
    }
}

#[tokio::test]
async fn focus_session_refuses_a_hidden_tab() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    fake.set_sessions(vec![super::sessions::SessionSummary {
        id: "hidden-tab".to_string(),
        title: "hidden".to_string(),
        kind: "ssh".to_string(),
        host_id: Some("host-hidden".to_string()),
        ..super::sessions::SessionSummary::default()
    }]);
    let error = call(&fake, "focus_session", json!({ "session": "hidden-tab" }))
        .await
        .expect_err("hidden tab");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "No available session is named \"hidden-tab\". Use list_sessions to see the tabs visible to MCP."
                .to_string()
        )
    );
    assert!(fake.focus_session_requests().is_empty());
}

#[test]
fn send_to_session_is_advertised_only_for_write_allowed_hosts_and_sessions_on() {
    let capabilities = CapabilityToggles::default();
    let confirm = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&confirm)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(names.contains(&"send_to_session"), "{names:?}");
    let spec = static_tool_specs()
        .into_iter()
        .find(|spec| spec.name == "send_to_session")
        .expect("send_to_session spec");
    assert_eq!(spec.class, ToolClass::SessionWrite);
    assert!(spec.host_scoped);
    assert!(!spec.annotations.read_only_hint);
    assert!(spec.annotations.destructive_hint);
    assert!(!spec.annotations.idempotent_hint);

    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let context = ToolsContext {
            capabilities,
            allowed_host_tools: allowed_tools(level, &capabilities),
            local_transfers_enabled: true,
        };
        let names: Vec<&str> = visible_tool_specs(&context)
            .iter()
            .map(|spec| spec.name)
            .collect();
        assert!(
            !names.contains(&"send_to_session"),
            "send_to_session leaked for {level:?}"
        );
    }
    let sessions_off = CapabilityToggles {
        sessions: false,
        ..CapabilityToggles::default()
    };
    let context = ToolsContext {
        capabilities: sessions_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &sessions_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&context)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(!names.contains(&"send_to_session"));
    let hidden = ToolsContext {
        capabilities,
        allowed_host_tools: Vec::new(),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&hidden)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(!names.contains(&"send_to_session"));
}

fn ssh_session(id: &str, host_id: &str) -> super::sessions::SessionSummary {
    super::sessions::SessionSummary {
        id: id.to_string(),
        title: "shell".to_string(),
        kind: "ssh".to_string(),
        host_id: Some(host_id.to_string()),
        ..super::sessions::SessionSummary::default()
    }
}

#[tokio::test]
async fn send_to_session_rejects_bad_text_before_the_backend_is_called() {
    let fake = basic_fake();
    fake.set_sessions(vec![ssh_session("tab-1", "host-1")]);
    for text in [
        "",
        "a\rb",
        "a\tb",
        "a\u{1b}b",
        "a\u{1b}[200~b",
        "a\u{202e}b",
        "a\u{0085}b",
    ] {
        assert_invalid_params(
            call(
                &fake,
                "send_to_session",
                json!({ "session": "tab-1", "text": text }),
            )
            .await,
            "text",
        );
    }
    let huge = "x".repeat(64 * 1024 + 1);
    assert_invalid_params(
        call(
            &fake,
            "send_to_session",
            json!({ "session": "tab-1", "text": huge }),
        )
        .await,
        "text",
    );
    assert!(fake.send_to_session_prepare_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.send_to_session_requests().is_empty());
}

#[tokio::test]
async fn send_to_session_refuses_local_serial_and_hidden_tabs_without_authorizing() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    fake.set_sessions(vec![
        super::sessions::SessionSummary {
            id: "local".to_string(),
            kind: "local".to_string(),
            ..super::sessions::SessionSummary::default()
        },
        super::sessions::SessionSummary {
            id: "serial".to_string(),
            kind: "serial".to_string(),
            ..super::sessions::SessionSummary::default()
        },
        ssh_session("hidden", "host-hidden"),
    ]);
    for session in ["local", "serial"] {
        let error = call(
            &fake,
            "send_to_session",
            json!({ "session": session, "text": "echo hi" }),
        )
        .await
        .expect_err("local and serial tabs cannot be written");
        assert_eq!(
            error,
            ToolCallError::ToolError(SESSION_WRITE_SSH_ONLY_MESSAGE.to_string()),
            "{session}"
        );
    }
    let error = call(
        &fake,
        "send_to_session",
        json!({ "session": "hidden", "text": "echo hi" }),
    )
    .await
    .expect_err("hidden tab");
    assert_eq!(
        error,
        ToolCallError::ToolError(unavailable_session_message("hidden"))
    );
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.send_to_session_requests().is_empty());
}

#[tokio::test]
async fn send_to_session_prepares_tail_preview_and_hashes_the_body_in_audit() {
    let fake = basic_fake();
    let body = "echo hi\nnext line\n";
    fake.set_sessions(vec![ssh_session("tab-1", "host-1")]);
    fake.set_session_write_tail("deploy@prod:~$ ");
    let result = call(
        &fake,
        "send_to_session",
        json!({ "session": "tab-1", "text": body }),
    )
    .await
    .expect("send_to_session succeeds");
    assert!(!result.is_error);
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["session_id"], "tab-1");
    assert_eq!(structured["bytes_written"], body.len());

    let auth = fake.authorize_calls().pop().expect("authorization context");
    assert_eq!(auth.tool_name, "send_to_session");
    assert_eq!(auth.tool_class, ToolClass::SessionWrite);
    assert_eq!(auth.host_id.as_deref(), Some("host-1"));
    let preview = auth.session_preview.expect("session preview");
    assert_eq!(preview.session_id, "tab-1");
    assert_eq!(preview.tail, "deploy@prod:~$ ");
    assert_eq!(preview.text, body);
    assert!(auth.arguments.get("session_preview").is_none());

    let requests = fake.send_to_session_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].text, body);
    assert_eq!(requests[0].host_id, "host-1");

    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.tool, "send_to_session");
    let serialized = serde_json::to_string(&record.arguments).expect("serialize arguments");
    assert!(!serialized.contains(body), "{serialized}");
    assert!(!serialized.contains("echo hi"), "{serialized}");
    assert_eq!(
        record.arguments["text_bytes"],
        serde_json::json!(body.len() as u64)
    );
    assert_eq!(
        record.arguments["text_sha256"],
        serde_json::json!(output_sha256(body))
    );
    let persisted = build_record(record, 0);
    assert!(persisted.argument_summary.contains("send_to_session"));
    assert!(persisted.argument_summary.contains("tab-1"));
    assert!(
        persisted
            .argument_summary
            .contains(&format!("{} bytes", body.len()))
    );
    assert!(persisted.argument_summary.contains(&output_sha256(body)));
    assert!(!persisted.argument_summary.contains("echo hi"));
}

#[tokio::test]
async fn send_to_session_refuses_when_the_session_nonce_changes_after_approval() {
    let fake = basic_fake();
    fake.set_sessions(vec![ssh_session("tab-1", "host-1")]);
    fake.set_session_write_nonce("tab-1", 7);
    fake.change_session_write_nonce_on_authorize("tab-1", 8);
    let error = call(
        &fake,
        "send_to_session",
        json!({ "session": "tab-1", "text": "echo hi" }),
    )
    .await
    .expect_err("changed nonce must refuse");
    assert_eq!(
        error,
        ToolCallError::ToolError(SESSION_WRITE_CHANGED_MESSAGE.to_string())
    );
    assert_eq!(fake.authorize_calls().len(), 1);
    assert!(fake.send_to_session_requests().is_empty());
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    assert!(
        !serde_json::to_string(&records[0].arguments)
            .expect("serialize")
            .contains("echo hi")
    );
}

async fn call_on(
    fake: &FakeBackend,
    connection: &ConnectionInfo,
    name: &str,
    arguments: Value,
) -> Result<ToolCallResult, ToolCallError> {
    dispatch_tool(
        fake,
        connection,
        name,
        Some(arguments),
        CancelToken::new(),
        ProgressReporter::disabled(),
        None,
    )
    .await
}

#[test]
fn job_tools_are_exec_and_filtered_by_exec_host_grant_and_hidden_hosts() {
    let specs = static_tool_specs();
    for name in JOB_TOOL_NAMES {
        let spec = specs
            .iter()
            .find(|spec| spec.name == name)
            .unwrap_or_else(|| panic!("{name} spec"));
        assert_eq!(spec.class, ToolClass::Exec);
        assert!(spec.host_scoped);
        assert!(spec.annotations.destructive_hint || name == "get_job");
        assert!(spec.annotations.open_world_hint);
    }
    let start = specs
        .iter()
        .find(|spec| spec.name == "start_job")
        .expect("start_job spec");
    assert_eq!(
        start.input_schema["properties"]["timeout_secs"]["default"],
        600
    );
    assert_eq!(
        start.input_schema["properties"]["timeout_secs"]["maximum"],
        3600
    );
    let get = specs
        .iter()
        .find(|spec| spec.name == "get_job")
        .expect("get_job spec");
    assert_eq!(
        get.input_schema["properties"]["max_bytes"]["default"],
        65536
    );
    assert_eq!(get.input_schema["properties"]["max_bytes"]["minimum"], 1024);
    assert_eq!(
        get.input_schema["properties"]["max_bytes"]["maximum"],
        1048576
    );

    let capabilities = CapabilityToggles::default();
    let confirm = ToolsContext {
        capabilities,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &capabilities),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&confirm)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for name in JOB_TOOL_NAMES {
        assert!(names.contains(&name), "{name} missing for exec host");
    }

    let exec_off = CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    };
    let off = ToolsContext {
        capabilities: exec_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &exec_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&off)
        .iter()
        .map(|spec| spec.name)
        .collect();
    for name in JOB_TOOL_NAMES {
        assert!(!names.contains(&name), "{name} leaked when exec off");
    }
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let context = ToolsContext {
            capabilities,
            allowed_host_tools: allowed_tools(level, &capabilities),
            local_transfers_enabled: true,
        };
        let names: Vec<&str> = visible_tool_specs(&context)
            .iter()
            .map(|spec| spec.name)
            .collect();
        for name in JOB_TOOL_NAMES {
            assert!(!names.contains(&name), "{name} leaked for {level:?}");
        }
    }
}

#[tokio::test]
async fn start_job_returns_id_and_get_job_advances_only_with_new_output() {
    let fake = basic_fake();
    fake.set_hold_jobs(true);
    let started = call(
        &fake,
        "start_job",
        json!({
            "host": "prod-web-1",
            "command": "make",
            "cwd": "/work",
            "stdin": "input\n"
        }),
    )
    .await
    .expect("start_job succeeds");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    assert!(!job_id.is_empty());
    let requests = fake.job_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].host_id, "host-1");
    assert_eq!(requests[0].cwd.as_deref(), Some("/work"));
    assert_eq!(requests[0].timeout_secs, Some(600));
    assert_eq!(requests[0].stdin.as_deref(), Some("input\n"));

    fake.push_job_output(&job_id, "first\n", "")
        .expect("push output");
    let first = call(&fake, "get_job", json!({ "job_id": job_id }))
        .await
        .expect("first poll");
    let structured = first.structured_content.expect("structured");
    assert_eq!(structured["status"], "running");
    assert_eq!(structured["stdout"], "first\n");
    assert_eq!(structured["stderr"], "");
    let cursor = structured["next_cursor"]
        .as_str()
        .expect("next cursor")
        .to_string();

    fake.push_job_output(&job_id, "second\n", "warn\n")
        .expect("push output");
    let second = call(
        &fake,
        "get_job",
        json!({ "job_id": job_id, "cursor": cursor }),
    )
    .await
    .expect("second poll");
    let structured = second.structured_content.expect("structured");
    assert_eq!(structured["stdout"], "second\n");
    assert_eq!(structured["stderr"], "warn\n");
    assert!(
        !structured["stdout"]
            .as_str()
            .unwrap_or_default()
            .contains("first")
    );

    let cancelled = call(&fake, "cancel_job", json!({ "job_id": job_id }))
        .await
        .expect("cancel running job");
    assert_eq!(
        cancelled.structured_content.expect("structured")["status"],
        "cancelled"
    );
    let finished = call(&fake, "cancel_job", json!({ "job_id": job_id }))
        .await
        .expect("cancelling a cancelled job succeeds");
    assert_eq!(
        finished.structured_content.expect("structured")["status"],
        "cancelled"
    );
}

#[tokio::test]
async fn cancelling_an_already_finished_job_succeeds() {
    let fake = basic_fake();
    fake.set_exec_outcome(ExecOutcome {
        exit_status: Some(3),
        signal: None,
        timed_out: false,
        stdout: "done\n".to_string(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 5,
    });
    let started = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "true" }),
    )
    .await
    .expect("start_job");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let cancelled = call(&fake, "cancel_job", json!({ "job_id": job_id }))
        .await
        .expect("cancel finished job");
    let structured = cancelled.structured_content.expect("structured");
    assert_eq!(structured["status"], "exited");
    assert_eq!(structured["exit_status"], 3);
}

#[tokio::test]
async fn job_argument_validation_and_foreign_cursors_are_invalid_params() {
    let fake = basic_fake();
    assert_invalid_params(
        call(
            &fake,
            "start_job",
            json!({ "host": "host-1", "command": "true", "timeout_secs": 0 }),
        )
        .await,
        "timeout_secs",
    );
    assert_invalid_params(
        call(
            &fake,
            "start_job",
            json!({ "host": "host-1", "command": "true", "timeout_secs": 3601 }),
        )
        .await,
        "timeout_secs",
    );
    let big_stdin = "x".repeat(65_537);
    assert_invalid_params(
        call(
            &fake,
            "start_job",
            json!({ "host": "host-1", "command": "cat", "stdin": big_stdin }),
        )
        .await,
        "stdin",
    );
    assert_invalid_params(call(&fake, "get_job", json!({})).await, "job_id");
    assert_invalid_params(
        call(&fake, "get_job", json!({ "job_id": "  " })).await,
        "job_id",
    );
    assert_invalid_params(call(&fake, "cancel_job", json!({})).await, "job_id");
    assert_invalid_params(
        call(
            &fake,
            "get_job",
            json!({ "job_id": "job-x", "max_bytes": 1023 }),
        )
        .await,
        "max_bytes",
    );
    assert_invalid_params(
        call(
            &fake,
            "get_job",
            json!({ "job_id": "job-x", "max_bytes": 1_048_577 }),
        )
        .await,
        "max_bytes",
    );
    assert_invalid_params(
        call(
            &fake,
            "get_job",
            json!({ "job_id": "job-x", "cursor": "not-a-cursor" }),
        )
        .await,
        "cursor",
    );

    let first = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "one" }),
    )
    .await
    .expect("start first");
    let first_id = first.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let second = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "two" }),
    )
    .await
    .expect("start second");
    let second_id = second.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let polled = call(&fake, "get_job", json!({ "job_id": first_id }))
        .await
        .expect("poll first");
    let cursor = polled.structured_content.expect("structured")["next_cursor"]
        .as_str()
        .expect("cursor")
        .to_string();
    assert_invalid_params(
        call(
            &fake,
            "get_job",
            json!({ "job_id": second_id, "cursor": cursor }),
        )
        .await,
        "cursor",
    );
}

#[tokio::test]
async fn hidden_host_starts_nothing_and_foreign_jobs_look_unknown() {
    let fake = basic_fake();
    fake.add_host(test_host("host-hidden", "secret", McpAccessLevel::Hidden));
    let error = call(
        &fake,
        "start_job",
        json!({ "host": "secret", "command": "true" }),
    )
    .await
    .expect_err("hidden host");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "No available host is named \"secret\". Use list_hosts to see the granted hosts."
                .to_string()
        )
    );
    assert!(fake.job_requests().is_empty());

    let connection_a = ConnectionInfo {
        connection_id: "conn-a".to_string(),
        ..ConnectionInfo::default()
    };
    let connection_b = ConnectionInfo {
        connection_id: "conn-b".to_string(),
        ..ConnectionInfo::default()
    };
    let started = call_on(
        &fake,
        &connection_a,
        "start_job",
        json!({ "host": "host-1", "command": "true" }),
    )
    .await
    .expect("start job");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();

    let unknown = call_on(
        &fake,
        &connection_a,
        "get_job",
        json!({ "job_id": "missing" }),
    )
    .await
    .expect_err("unknown job");
    let foreign = call_on(&fake, &connection_b, "get_job", json!({ "job_id": job_id }))
        .await
        .expect_err("foreign job");
    assert_eq!(
        unknown,
        ToolCallError::ToolError("No available job is named \"missing\".".to_string())
    );
    assert_eq!(
        foreign,
        ToolCallError::ToolError(format!("No available job is named \"{job_id}\"."))
    );
    let foreign_cancel = call_on(
        &fake,
        &connection_b,
        "cancel_job",
        json!({ "job_id": job_id }),
    )
    .await
    .expect_err("foreign cancel");
    assert_eq!(
        foreign_cancel,
        ToolCallError::ToolError(format!("No available job is named \"{job_id}\"."))
    );
}

#[tokio::test]
async fn start_job_still_needs_approval_but_job_polling_does_not() {
    let fake = basic_fake();
    fake.set_authorization(Authorization::NeedsConfirm(
        "The user must confirm this command.".to_string(),
    ));
    let error = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "true", "stdin": "data" }),
    )
    .await
    .expect_err("start needs approval");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user must confirm this command.".to_string())
    );
    assert!(fake.job_requests().is_empty());
    let start_auth = fake.authorize_calls().pop().expect("start authorization");
    assert_eq!(start_auth.tool_name, "start_job");
    assert_eq!(start_auth.tool_class, ToolClass::Exec);
    assert_eq!(start_auth.host_id.as_deref(), Some("host-1"));
    assert_eq!(start_auth.arguments["timeout_secs"], 600);
    assert_eq!(start_auth.arguments["stdin"], "data");

    fake.set_authorization(Authorization::Allow { approved: false });
    let started = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "true" }),
    )
    .await
    .expect("start approved");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();

    fake.set_authorization(Authorization::NeedsConfirm(
        "Confirming again would be wrong.".to_string(),
    ));
    let polled = call(&fake, "get_job", json!({ "job_id": job_id }))
        .await
        .expect("polling does not ask again");
    assert_eq!(
        polled.structured_content.expect("structured")["status"],
        "exited"
    );
    let cancelled = call(&fake, "cancel_job", json!({ "job_id": job_id }))
        .await
        .expect("cancelling does not ask again");
    assert_eq!(
        cancelled.structured_content.expect("structured")["status"],
        "exited"
    );
    let calls = fake.authorize_calls();
    let poll_auth = calls
        .iter()
        .rev()
        .find(|call| call.tool_name == "get_job")
        .expect("get authorization");
    assert_eq!(poll_auth.host_id.as_deref(), Some("host-1"));
    assert!(
        calls
            .iter()
            .any(|call| call.tool_name == "cancel_job" && call.host_id.as_deref() == Some("host-1"))
    );
}

#[tokio::test]
async fn connection_close_cancels_and_drops_only_that_connections_jobs() {
    let fake = basic_fake();
    fake.set_hold_jobs(true);
    let connection_a = ConnectionInfo {
        connection_id: "conn-a".to_string(),
        ..ConnectionInfo::default()
    };
    let connection_b = ConnectionInfo {
        connection_id: "conn-b".to_string(),
        ..ConnectionInfo::default()
    };
    let first = call_on(
        &fake,
        &connection_a,
        "start_job",
        json!({ "host": "host-1", "command": "one" }),
    )
    .await
    .expect("start a");
    let first_id = first.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let second = call_on(
        &fake,
        &connection_b,
        "start_job",
        json!({ "host": "host-1", "command": "two" }),
    )
    .await
    .expect("start b");
    let second_id = second.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();

    crate::backend::McpBackend::connection_closed(&fake, "conn-a");
    assert_eq!(fake.cancelled_jobs(), 1);
    let dropped = call_on(
        &fake,
        &connection_a,
        "get_job",
        json!({ "job_id": first_id }),
    )
    .await
    .expect_err("closed connection job is dropped");
    assert_eq!(
        dropped,
        ToolCallError::ToolError(format!("No available job is named \"{first_id}\"."))
    );
    let still_there = call_on(
        &fake,
        &connection_b,
        "get_job",
        json!({ "job_id": second_id }),
    )
    .await
    .expect("other connection job survives");
    assert_eq!(
        still_there.structured_content.expect("structured")["status"],
        "running"
    );
}

#[tokio::test]
async fn start_job_audit_keeps_command_and_omits_stdin_and_output_bodies() {
    let fake = basic_fake();
    fake.set_exec_outcome(ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "secret output body\n".to_string(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 1,
    });
    let started = call(
        &fake,
        "start_job",
        json!({
            "host": "host-1",
            "command": "echo secret output body",
            "stdin": "super-secret-stdin"
        }),
    )
    .await
    .expect("start_job");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let records = fake.audit_records();
    let start_record = records
        .iter()
        .find(|record| record.tool == "start_job")
        .expect("start audit");
    assert!(
        !serde_json::to_string(&start_record.arguments)
            .expect("serialize")
            .contains("super-secret-stdin")
    );
    let persisted_start = build_record(start_record, 0);
    assert_eq!(
        persisted_start.command_text.as_deref(),
        Some("echo secret output body")
    );
    assert!(persisted_start.output_prefix.is_none());

    call(&fake, "get_job", json!({ "job_id": job_id }))
        .await
        .expect("get_job");
    let records = fake.audit_records();
    let poll_record = records
        .iter()
        .find(|record| record.tool == "get_job")
        .expect("get audit");
    assert!(poll_record.output_text.is_some());
    let persisted_poll = build_record(poll_record, 0);
    assert!(persisted_poll.output_bytes.unwrap_or_default() > 0);
    assert!(persisted_poll.output_sha256.is_some());
    assert!(persisted_poll.output_prefix.is_none());
    let with_body = build_record(poll_record, 1024);
    assert!(
        with_body
            .output_prefix
            .as_deref()
            .is_some_and(|body| body.contains("secret output body"))
    );
}

#[tokio::test]
async fn retained_job_output_drops_oldest_bytes_and_reports_the_gap() {
    let fake = basic_fake();
    let total_stdout = 1_048_576 + 500;
    let total_stderr = 1_048_576 + 10;
    fake.set_exec_outcome(ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "a".repeat(total_stdout),
        stderr: "b".repeat(total_stderr),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 1,
    });
    let started = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "yes" }),
    )
    .await
    .expect("start_job");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let first = call(
        &fake,
        "get_job",
        json!({ "job_id": job_id, "max_bytes": 1024 }),
    )
    .await
    .expect("poll");
    let structured = first.structured_content.expect("structured");
    assert_eq!(structured["status"], "exited");
    assert_eq!(structured["stdout_truncated"], true);
    assert_eq!(structured["stderr_truncated"], true);
    assert_eq!(structured["stdout_dropped_bytes"], 500);
    assert_eq!(structured["stderr_dropped_bytes"], 10);
    assert_eq!(structured["stdout"].as_str().map(str::len), Some(1024));
    assert_eq!(structured["stderr"].as_str().map(str::len), Some(1024));
    let cursor = structured["next_cursor"]
        .as_str()
        .expect("next cursor")
        .to_string();

    let second = call(
        &fake,
        "get_job",
        json!({ "job_id": job_id, "cursor": cursor, "max_bytes": 1024 }),
    )
    .await
    .expect("second poll");
    let structured = second.structured_content.expect("structured");
    assert_eq!(structured["stdout_truncated"], false);
    assert_eq!(structured["stdout_dropped_bytes"], 0);
    assert_eq!(structured["stdout"].as_str().map(str::len), Some(1024));
}

#[tokio::test]
async fn job_limits_reject_a_start_without_running_anything() {
    let fake = basic_fake();
    fake.set_hold_jobs(true);
    let connection = ConnectionInfo {
        connection_id: "conn-limit".to_string(),
        ..ConnectionInfo::default()
    };
    for index in 0..4 {
        call_on(
            &fake,
            &connection,
            "start_job",
            json!({ "host": "host-1", "command": format!("job {index}") }),
        )
        .await
        .expect("within connection limit");
    }
    let requests_before = fake.job_requests().len();
    let error = call_on(
        &fake,
        &connection,
        "start_job",
        json!({ "host": "host-1", "command": "one too many" }),
    )
    .await
    .expect_err("connection limit");
    match error {
        ToolCallError::ToolError(message) => assert!(message.contains("running jobs"), "{message}"),
        other => panic!("expected tool error, got {other:?}"),
    }
    assert_eq!(fake.job_requests().len(), requests_before);

    let host_fake = basic_fake();
    host_fake.set_hold_jobs(true);
    for index in 0..4 {
        let connection = ConnectionInfo {
            connection_id: format!("host-conn-{index}"),
            ..ConnectionInfo::default()
        };
        call_on(
            &host_fake,
            &connection,
            "start_job",
            json!({ "host": "host-1", "command": "job" }),
        )
        .await
        .expect("within host limit");
    }
    let extra = ConnectionInfo {
        connection_id: "host-conn-extra".to_string(),
        ..ConnectionInfo::default()
    };
    let error = call_on(
        &host_fake,
        &extra,
        "start_job",
        json!({ "host": "host-1", "command": "one too many" }),
    )
    .await
    .expect_err("host limit");
    match error {
        ToolCallError::ToolError(message) => assert!(message.contains("Host host-1"), "{message}"),
        other => panic!("expected tool error, got {other:?}"),
    }
    assert_eq!(host_fake.job_requests().len(), 4);

    let process_fake = FakeBackend::new();
    process_fake.set_hold_jobs(true);
    for index in 0..9 {
        process_fake.add_host(test_host(
            &format!("host-p{index}"),
            &format!("process-{index}"),
            McpAccessLevel::Confirm,
        ));
    }
    for connection_index in 0..8 {
        let connection = ConnectionInfo {
            connection_id: format!("process-conn-{connection_index}"),
            ..ConnectionInfo::default()
        };
        for _ in 0..4 {
            call_on(
                &process_fake,
                &connection,
                "start_job",
                json!({ "host": format!("host-p{connection_index}"), "command": "job" }),
            )
            .await
            .expect("within process limit");
        }
    }
    let extra = ConnectionInfo {
        connection_id: "process-conn-extra".to_string(),
        ..ConnectionInfo::default()
    };
    let error = call_on(
        &process_fake,
        &extra,
        "start_job",
        json!({ "host": "host-p8", "command": "one too many" }),
    )
    .await
    .expect_err("process limit");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(message.contains("32 running jobs"), "{message}")
        }
        other => panic!("expected tool error, got {other:?}"),
    }
    assert_eq!(process_fake.job_requests().len(), 32);
}

#[tokio::test]
async fn cancelled_start_job_creates_no_job() {
    let fake = basic_fake();
    let connection = ConnectionInfo::default();
    let cancel = CancelToken::new();
    cancel.cancel();
    let error = dispatch_tool(
        &fake,
        &connection,
        "start_job",
        Some(json!({ "host": "host-1", "command": "true" })),
        cancel,
        ProgressReporter::disabled(),
        None,
    )
    .await
    .expect_err("cancelled start");
    assert_eq!(
        error,
        ToolCallError::ToolError("The command was cancelled.".to_string())
    );
    assert!(fake.job_requests().is_empty());
}

#[tokio::test]
async fn held_jobs_finish_release_and_start_errors_keep_no_job() {
    let fake = basic_fake();
    fake.set_hold_jobs(true);
    let started = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "build" }),
    )
    .await
    .expect("held start");
    let job_id = started.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    let running = call(&fake, "get_job", json!({ "job_id": job_id }))
        .await
        .expect("running poll");
    assert_eq!(
        running.structured_content.expect("structured")["status"],
        "running"
    );
    fake.finish_job(&job_id);
    let finished = call(&fake, "get_job", json!({ "job_id": job_id }))
        .await
        .expect("finished poll");
    assert_eq!(
        finished.structured_content.expect("structured")["status"],
        "exited"
    );

    let second = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "second" }),
    )
    .await
    .expect("second held start");
    let second_id = second.structured_content.expect("structured")["job_id"]
        .as_str()
        .expect("job id")
        .to_string();
    fake.release_jobs();
    let released = call(&fake, "get_job", json!({ "job_id": second_id }))
        .await
        .expect("released poll");
    assert_eq!(
        released.structured_content.expect("structured")["status"],
        "exited"
    );

    fake.set_job_start_error(Some("connection refused".to_string()));
    let before = fake.job_requests().len();
    let error = call(
        &fake,
        "start_job",
        json!({ "host": "host-1", "command": "third" }),
    )
    .await
    .expect_err("start error");
    assert_eq!(
        error,
        ToolCallError::ToolError("connection refused".to_string())
    );
    assert_eq!(fake.job_requests().len(), before);
}

fn saved_snippet(
    id: &str,
    name: &str,
    command_text: &str,
    scope_type: &str,
    scope_id: Option<&str>,
) -> tterm_core::command_library::models::SavedCommand {
    tterm_core::command_library::models::SavedCommand {
        id: id.to_string(),
        name: name.to_string(),
        command_text: command_text.to_string(),
        description: format!("{name} description"),
        scope_type: scope_type.to_string(),
        scope_id: scope_id.map(str::to_string),
        shell_type: "any".to_string(),
        platform: "any".to_string(),
        is_favorite: false,
        confirm_before_run: false,
        sort_order: 0,
        use_count: 7,
        last_used_at: Some(1),
        created_at: 1,
        updated_at: 1,
        tags: vec!["ops".to_string()],
        variables: Vec::new(),
    }
}

fn snippet_variable(
    name: &str,
    value_type: &str,
    required: bool,
    default_value: Option<&str>,
    options_json: Option<&str>,
) -> tterm_core::command_library::models::CommandVariable {
    tterm_core::command_library::models::CommandVariable {
        name: name.to_string(),
        label: name.to_string(),
        value_type: value_type.to_string(),
        default_value: default_value.map(str::to_string),
        options_json: options_json.map(str::to_string),
        is_required: required,
        position: 0,
    }
}

#[test]
fn snippet_tools_have_the_expected_classes_and_exec_toggle() {
    let specs = static_tool_specs();
    let list = specs
        .iter()
        .find(|spec| spec.name == "list_snippets")
        .expect("list_snippets spec");
    assert_eq!(list.class, ToolClass::Read);
    assert!(!list.host_scoped);
    assert!(list.annotations.read_only_hint);
    let run = specs
        .iter()
        .find(|spec| spec.name == "run_snippet")
        .expect("run_snippet spec");
    assert_eq!(run.class, ToolClass::Exec);
    assert!(run.host_scoped);
    assert!(!run.annotations.read_only_hint);
    assert!(run.annotations.destructive_hint);
    let off = CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    };
    assert!(!off.allows_tool("list_snippets"));
    assert!(!off.allows_tool("run_snippet"));
}

#[tokio::test]
async fn list_snippets_lists_only_marked_visible_snippets_and_filters_query() {
    let fake = basic_fake();
    fake.add_host(test_host("host-2", "staging-db", McpAccessLevel::Confirm));
    fake.add_host(test_host(
        "host-hidden",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    let global = saved_snippet("global", "Disk usage", "df -h", "global", None);
    let mut with_secret =
        saved_snippet("secret", "Secret check", "login {{token}}", "global", None);
    with_secret.variables = vec![snippet_variable(
        "token",
        "secret",
        true,
        Some("never-return-this-default"),
        None,
    )];
    let scoped = saved_snippet(
        "scoped",
        "App logs",
        "tail /var/log/app.log",
        "profile",
        Some("host-1"),
    );
    let other_scoped = saved_snippet(
        "other-scoped",
        "Other logs",
        "tail /var/log/other.log",
        "profile",
        Some("host-2"),
    );
    let hidden_scoped = saved_snippet(
        "hidden-scoped",
        "Hidden logs",
        "tail /var/log/hidden.log",
        "profile",
        Some("host-hidden"),
    );
    let unmarked = saved_snippet("unmarked", "Unmarked", "uptime", "global", None);
    for command in [
        global,
        with_secret,
        scoped,
        other_scoped,
        hidden_scoped,
        unmarked,
    ] {
        fake.add_snippet(command);
    }
    fake.set_enabled_snippets(vec![
        "global".to_string(),
        "secret".to_string(),
        "scoped".to_string(),
        "other-scoped".to_string(),
        "hidden-scoped".to_string(),
    ]);

    let all = call(&fake, "list_snippets", json!({}))
        .await
        .expect("list snippets");
    let structured = all.structured_content.expect("structured");
    let ids: Vec<&str> = structured["snippets"]
        .as_array()
        .expect("snippets")
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(ids, ["global", "secret", "scoped", "other-scoped"]);
    let serialized = structured.to_string();
    assert!(!serialized.contains("unmarked"));
    assert!(!serialized.contains("hidden-scoped"));
    assert!(!serialized.contains("use_count"));
    assert!(!serialized.contains("never-return-this-default"));
    let secret_item = structured["snippets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "secret")
        .expect("secret snippet item");
    assert!(secret_item["variables"][0].get("default_value").is_none());

    let host = call(&fake, "list_snippets", json!({ "host": "prod-web-1" }))
        .await
        .expect("list host snippets");
    let host_ids: Vec<String> = host.structured_content.expect("structured")["snippets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(host_ids, ["global", "secret", "scoped"]);

    let query = call(&fake, "list_snippets", json!({ "query": "APP LOG" }))
        .await
        .expect("query snippets");
    let query_structured = query.structured_content.expect("structured");
    let query_ids: Vec<&str> = query_structured["snippets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert_eq!(query_ids, ["scoped"]);

    let hidden = call(&fake, "list_snippets", json!({ "host": "secret-host" }))
        .await
        .expect_err("hidden host resolves as unavailable");
    assert_eq!(
        hidden,
        ToolCallError::ToolError(
            "No available host is named \"secret-host\". Use list_hosts to see the granted hosts."
                .to_string()
        )
    );
}

#[tokio::test]
async fn run_snippet_renders_variables_and_still_requires_approval() {
    use tterm_core::mcp::audit::build_record;

    let fake = basic_fake();
    let mut snippet = saved_snippet(
        "render",
        "Render test",
        "run {{name}}|{{optional}}|{{choice}}|{{count}}|{{value}}|{{literal}}",
        "global",
        None,
    );
    snippet.variables = vec![
        snippet_variable("name", "text", true, None, None),
        snippet_variable("optional", "text", false, Some("ignored-default"), None),
        snippet_variable("choice", "choice", true, None, Some(r#"["dev","prod"]"#)),
        snippet_variable("count", "number", false, None, None),
        snippet_variable("value", "text", false, None, None),
    ];
    fake.add_snippet(snippet);
    fake.set_enabled_snippets(vec!["render".to_string()]);
    fake.set_authorization(Authorization::NeedsConfirm(
        "The user must confirm this command.".to_string(),
    ));
    let arguments = json!({
        "host": "prod-web-1",
        "snippet": "Render test",
        "variables": {
            "name": "{{choice}}",
            "choice": "prod",
            "count": "3"
        }
    });
    let error = call(&fake, "run_snippet", arguments.clone())
        .await
        .expect_err("confirm is still required");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user must confirm this command.".to_string())
    );
    assert!(fake.run_command_requests().is_empty());
    let calls = fake.authorize_calls();
    let last = calls.last().expect("authorize call");
    assert_eq!(last.tool_name, "run_snippet");
    assert_eq!(last.tool_class, ToolClass::Exec);
    assert_eq!(last.host_id.as_deref(), Some("host-1"));
    assert_eq!(
        last.arguments["command"],
        "run {{choice}}||prod|3||{{literal}}"
    );
    assert_eq!(last.arguments["snippet_name"], "Render test");
    let records = fake.audit_records();
    let record = records.last().expect("audit record");
    assert_eq!(record.tool, "run_snippet");
    assert!(record.arguments.get("variables").is_none());
    assert_eq!(
        record.arguments["variable_names"],
        json!(["name", "choice", "count"])
    );
    assert_eq!(
        record.arguments["command"],
        "run {{choice}}||prod|3||{{literal}}"
    );
    let built = build_record(record, 0);
    assert_eq!(
        built.command_text.as_deref(),
        Some("run {{choice}}||prod|3||{{literal}}")
    );

    fake.set_authorization(Authorization::Allow { approved: true });
    let result = call(&fake, "run_snippet", arguments)
        .await
        .expect("run snippet");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["snippet_id"], "render");
    assert_eq!(structured["snippet_name"], "Render test");
    assert_eq!(structured["host"]["id"], "host-1");
    assert_eq!(structured["exit_status"], 0);
    let requests = fake.run_command_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].command, "run {{choice}}||prod|3||{{literal}}");
    assert_eq!(requests[0].timeout_secs, Some(60));
    assert_eq!(requests[0].max_output_bytes, Some(65_536));
    assert_eq!(fake.snippet_uses(), ["render"]);
}

#[tokio::test]
async fn run_snippet_refuses_secret_platform_and_bad_variables() {
    let fake = basic_fake();
    let mut secret = saved_snippet("secret", "Secret", "login {{token}}", "global", None);
    secret.variables = vec![snippet_variable("token", "secret", true, None, None)];
    let mut platform = saved_snippet("platform", "Linux only", "uname", "global", None);
    platform.platform = "linux".to_string();
    let mut choices = saved_snippet(
        "choices",
        "Choices",
        "echo {{env}} {{count}}",
        "global",
        None,
    );
    choices.variables = vec![
        snippet_variable("env", "choice", true, None, Some(r#"["dev","prod"]"#)),
        snippet_variable("count", "number", false, None, None),
    ];
    fake.add_snippet(secret);
    fake.add_snippet(platform);
    fake.add_snippet(choices);
    fake.set_enabled_snippets(vec![
        "secret".to_string(),
        "platform".to_string(),
        "choices".to_string(),
    ]);

    let error = call(
        &fake,
        "run_snippet",
        json!({
            "host": "prod-web-1",
            "snippet": "Secret",
            "variables": { "token": "test-secret-value" }
        }),
    )
    .await
    .expect_err("secret snippet is refused");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "This snippet has a secret variable and cannot be run through MCP. Insert it from the command library instead."
                .to_string()
        )
    );
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.run_command_requests().is_empty());
    let records = fake.audit_records();
    let secret_record = records.last().expect("audit record");
    assert!(
        !serde_json::to_string(&secret_record.arguments)
            .unwrap()
            .contains("test-secret-value")
    );

    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "prod-web-1", "snippet": "Linux only" }),
    )
    .await
    .expect_err("platform snippet is refused");
    assert!(
        matches!(error, ToolCallError::ToolError(message) if message.contains("platform") && message.contains("linux"))
    );
    assert!(fake.authorize_calls().is_empty());

    for (variables, needle) in [
        (json!({}), "env"),
        (json!({ "env": "qa" }), "one of"),
        (json!({ "env": "dev", "count": "many" }), "number"),
        (json!({ "env": "dev", "extra": "x" }), "no variable named"),
    ] {
        let error = call(
            &fake,
            "run_snippet",
            json!({
                "host": "prod-web-1",
                "snippet": "Choices",
                "variables": variables
            }),
        )
        .await
        .expect_err("invalid variables fail");
        match error {
            ToolCallError::ToolError(message) => assert!(message.contains(needle), "{message}"),
            other => panic!("expected tool error, got {other:?}"),
        }
    }
    assert!(fake.authorize_calls().is_empty());
}

#[tokio::test]
async fn run_snippet_enforces_profile_scope_hidden_host_duplicates_and_exec_toggle() {
    let fake = basic_fake();
    fake.add_host(test_host("host-2", "staging-db", McpAccessLevel::Confirm));
    let scoped = saved_snippet(
        "scoped",
        "Logs",
        "tail /var/log/app.log",
        "profile",
        Some("host-1"),
    );
    let duplicate_a = saved_snippet("dup-a", "Shared", "echo a", "global", None);
    let duplicate_b = saved_snippet("dup-b", "Shared", "echo b", "global", None);
    let unmarked = saved_snippet("unmarked", "Unmarked", "uptime", "global", None);
    for command in [scoped, duplicate_a, duplicate_b, unmarked] {
        fake.add_snippet(command);
    }
    fake.set_enabled_snippets(vec![
        "scoped".to_string(),
        "dup-a".to_string(),
        "dup-b".to_string(),
    ]);
    let unavailable = "No available snippet is named \"%s\". Use list_snippets to see the snippets available to MCP.";

    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "staging-db", "snippet": "Logs" }),
    )
    .await
    .expect_err("other host scope is refused");
    assert_eq!(
        error,
        ToolCallError::ToolError(unavailable.replace("%s", "Logs"))
    );
    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "prod-web-1", "snippet": "Unmarked" }),
    )
    .await
    .expect_err("unmarked snippet is hidden");
    assert_eq!(
        error,
        ToolCallError::ToolError(unavailable.replace("%s", "Unmarked"))
    );
    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "prod-web-1", "snippet": "Shared" }),
    )
    .await
    .expect_err("duplicate name is refused");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(message.contains("dup-a"), "{message}");
            assert!(message.contains("dup-b"), "{message}");
        }
        other => panic!("expected tool error, got {other:?}"),
    }
    assert!(fake.authorize_calls().is_empty());

    let result = call(
        &fake,
        "run_snippet",
        json!({ "host": "prod-web-1", "snippet": "scoped" }),
    )
    .await
    .expect("profile snippet runs on its own host");
    assert_eq!(
        result.structured_content.expect("structured")["snippet_id"],
        "scoped"
    );

    fake.add_host(test_host(
        "host-hidden",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "secret-host", "snippet": "Logs" }),
    )
    .await
    .expect_err("hidden host is unavailable");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "No available host is named \"secret-host\". Use list_hosts to see the granted hosts."
                .to_string()
        )
    );

    let exec_off = CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    };
    fake.set_capabilities(exec_off);
    let context = ToolsContext {
        capabilities: exec_off,
        allowed_host_tools: allowed_tools(McpAccessLevel::Confirm, &exec_off),
        local_transfers_enabled: true,
    };
    let names: Vec<&str> = visible_tool_specs(&context)
        .iter()
        .map(|spec| spec.name)
        .collect();
    assert!(!names.contains(&"list_snippets"));
    assert!(!names.contains(&"run_snippet"));
    let error = call(&fake, "list_snippets", json!({}))
        .await
        .expect_err("exec off denies listing snippets");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "This MCP capability is turned off in the AI access settings.".to_string()
        )
    );
    let before = fake.run_command_requests().len();
    let error = call(
        &fake,
        "run_snippet",
        json!({ "host": "prod-web-1", "snippet": "scoped" }),
    )
    .await
    .expect_err("exec off denies running snippets");
    assert_eq!(
        error,
        ToolCallError::ToolError(
            "This MCP capability is turned off in the AI access settings.".to_string()
        )
    );
    assert_eq!(fake.run_command_requests().len(), before);
}

#[tokio::test]
async fn completed_jobs_cap_at_sixteen_and_drop_the_oldest() {
    let fake = basic_fake();
    let mut ids = Vec::new();
    for index in 0..17 {
        let started = call(
            &fake,
            "start_job",
            json!({ "host": "host-1", "command": format!("job {index}") }),
        )
        .await
        .expect("start finished job");
        ids.push(
            started.structured_content.expect("structured")["job_id"]
                .as_str()
                .expect("job id")
                .to_string(),
        );
    }
    let oldest = call(&fake, "get_job", json!({ "job_id": ids[0] }))
        .await
        .expect_err("oldest completed job dropped");
    assert_eq!(
        oldest,
        ToolCallError::ToolError(format!("No available job is named \"{}\".", ids[0]))
    );
    let newest = call(&fake, "get_job", json!({ "job_id": ids[16] }))
        .await
        .expect("newest completed job stays readable");
    assert_eq!(
        newest.structured_content.expect("structured")["status"],
        "exited"
    );
}

#[tokio::test]
async fn run_command_many_validates_arguments_and_limits() {
    let fake = basic_fake();
    assert_invalid_params(
        call(&fake, "run_command_many", json!({ "command": "uptime" })).await,
        "hosts",
    );
    assert_invalid_params(
        call(
            &fake,
            "run_command_many",
            json!({ "hosts": ["host-1"], "group": "prod/web", "command": "uptime" }),
        )
        .await,
        "not both",
    );
    assert_invalid_params(
        call(
            &fake,
            "run_command_many",
            json!({ "hosts": [], "command": "uptime" }),
        )
        .await,
        "empty",
    );
    assert_invalid_params(
        call(
            &fake,
            "run_command_many",
            json!({ "hosts": ["host-1"], "command": "   " }),
        )
        .await,
        "command",
    );
    let large_stdin = "x".repeat(65_537);
    assert_invalid_params(
        call(
            &fake,
            "run_command_many",
            json!({ "hosts": ["host-1"], "command": "cat", "stdin": large_stdin }),
        )
        .await,
        "stdin",
    );
    for arguments in [
        json!({ "hosts": ["host-1"], "command": "uptime", "timeout_secs": 0 }),
        json!({ "hosts": ["host-1"], "command": "uptime", "timeout_secs": 601 }),
        json!({ "hosts": ["host-1"], "command": "uptime", "max_output_bytes": 1023 }),
        json!({ "hosts": ["host-1"], "command": "uptime", "max_output_bytes": 1_048_577 }),
        json!({ "hosts": ["host-1"], "command": "uptime", "max_concurrency": 0 }),
        json!({ "hosts": ["host-1"], "command": "uptime", "max_concurrency": 9 }),
    ] {
        assert!(
            call(&fake, "run_command_many", arguments).await.is_err(),
            "out-of-range argument should fail validation"
        );
    }
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.run_command_requests().is_empty());

    let too_many: Vec<String> = (0..=super::exec_many::MAX_BATCH_HOSTS)
        .map(|index| format!("host-{index}"))
        .collect();
    let error = call(
        &fake,
        "run_command_many",
        json!({ "hosts": too_many, "command": "uptime" }),
    )
    .await
    .expect_err("too many hosts is a tool error");
    match error {
        ToolCallError::ToolError(message) => assert!(message.contains("at most 20"), "{message}"),
        other => panic!("expected tool error, got {other:?}"),
    }

    let group_fake = FakeBackend::new();
    for index in 0..=super::exec_many::MAX_BATCH_HOSTS {
        let mut host = test_host(
            &format!("group-{index}"),
            &format!("group-host-{index}"),
            McpAccessLevel::Confirm,
        );
        host.group_path = Some("prod/web".to_string());
        group_fake.add_host(host);
    }
    let error = call(
        &group_fake,
        "run_command_many",
        json!({ "group": "prod/web", "command": "uptime" }),
    )
    .await
    .expect_err("oversized group is a tool error");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(message.contains("more than 20"), "{message}");
            assert!(message.contains("narrow"), "{message}");
        }
        other => panic!("expected tool error, got {other:?}"),
    }
    assert!(group_fake.authorize_calls().is_empty());
}

#[tokio::test]
async fn run_command_many_dedups_hosts_and_reports_mixed_results_and_audits() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake.add_host(test_host(
        "host-2",
        "staging-web-2",
        McpAccessLevel::Confirm,
    ));
    fake.add_host(test_host(
        "host-hidden",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    fake.set_host_authorization(
        "host-2",
        Authorization::Deny("The user denied this host.".to_string()),
    );
    fake.set_exec_outcome(ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 42,
    });
    let result = call(
        &fake,
        "run_command_many",
        json!({
            "hosts": ["host-1", "host-1", "host-2", "missing", "secret-host"],
            "command": "uptime",
            "cwd": "/srv",
            "timeout_secs": 30,
            "stdin": "input"
        }),
    )
    .await
    .expect("batch returns per-host results");
    let structured = result.structured_content.expect("structured");
    let rows = structured["results"].as_array().expect("results array");
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["selector"], "host-1");
    assert_eq!(rows[0]["status"], "ok");
    assert_eq!(rows[0]["exit_status"], 0);
    assert_eq!(rows[0]["stdout"], "ok\n");
    assert_eq!(rows[0]["duration_ms"], 42);
    assert_eq!(rows[0]["host"]["id"], "host-1");
    assert_eq!(rows[1]["selector"], "host-2");
    assert_eq!(rows[1]["status"], "denied");
    assert_eq!(rows[1]["error"], "The user denied this host.");
    assert_eq!(rows[1]["host"]["id"], "host-2");
    assert_eq!(rows[2]["selector"], "missing");
    assert_eq!(rows[2]["status"], "error");
    assert!(rows[2]["host"].is_null());
    assert!(
        rows[2]["error"]
            .as_str()
            .is_some_and(|text| text.contains("missing"))
    );
    assert_eq!(rows[3]["selector"], "secret-host");
    assert_eq!(rows[3]["status"], "error");
    assert!(rows[3]["host"].is_null());
    assert!(
        rows[3]["error"]
            .as_str()
            .is_some_and(|text| text.contains("secret-host"))
    );
    assert_eq!(structured["summary"]["total"], 4);
    assert_eq!(structured["summary"]["succeeded"], 1);
    assert_eq!(structured["summary"]["failed"], 2);
    assert_eq!(structured["summary"]["denied"], 1);
    assert_eq!(structured["summary"]["timed_out"], 0);
    assert_eq!(structured["summary"]["cancelled"], 0);
    let text = &result.content[0].text;
    assert!(
        text.contains("--- stdout (untrusted remote output) ---"),
        "{text}"
    );
    assert!(text.contains("ok"), "{text}");

    let auth_calls = fake.authorize_calls();
    assert_eq!(auth_calls.len(), 2);
    assert_eq!(auth_calls[0].tool_name, "run_command_many");
    assert_eq!(auth_calls[0].tool_class, ToolClass::Exec);
    assert_eq!(auth_calls[0].host_id.as_deref(), Some("host-1"));
    assert_eq!(auth_calls[0].arguments["command"], "uptime");
    assert_eq!(auth_calls[0].arguments["cwd"], "/srv");
    assert_eq!(auth_calls[0].arguments["timeout_secs"], 30);
    assert_eq!(auth_calls[0].arguments["stdin"], "input");
    assert_eq!(auth_calls[1].host_id.as_deref(), Some("host-2"));

    let requests = fake.run_command_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].host_id, "host-1");
    assert_eq!(requests[0].timeout_secs, Some(30));
    assert_eq!(requests[0].max_output_bytes, Some(16_384));
    assert_eq!(requests[0].cwd.as_deref(), Some("/srv"));
    assert_eq!(requests[0].stdin.as_deref(), Some("input"));

    let records = fake.audit_records();
    assert_eq!(records.len(), 2, "one per resolved host, no outer row");
    let denied = records
        .iter()
        .find(|record| record.host_id.as_deref() == Some("host-2"))
        .expect("denied audit row");
    assert_eq!(denied.tool, "run_command_many");
    assert_eq!(denied.host_name.as_deref(), Some("staging-web-2"));
    assert_eq!(denied.authorization, AuditAuthorization::Denied);
    assert_eq!(denied.result, AuditResult::Denied);
    assert_eq!(
        denied.deny_reason.as_deref(),
        Some("The user denied this host.")
    );
    let executed = records
        .iter()
        .find(|record| record.host_id.as_deref() == Some("host-1"))
        .expect("executed audit row");
    assert_eq!(executed.tool, "run_command_many");
    assert_eq!(executed.host_name.as_deref(), Some("prod-web-1"));
    assert_eq!(executed.authorization, AuditAuthorization::Allowed);
    assert_eq!(executed.result, AuditResult::Success);
    assert_eq!(executed.exit_status, Some(0));
    assert_eq!(executed.duration_ms, 42);
    assert!(
        executed
            .output_text
            .as_deref()
            .is_some_and(|text| text.contains("ok"))
    );
}

#[tokio::test]
async fn run_command_many_by_group_keeps_hidden_hosts_out_of_results() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    let mut second = test_host("host-2", "prod-web-2", McpAccessLevel::Confirm);
    second.group_path = Some("prod/web".to_string());
    fake.add_host(second);
    let mut hidden = test_host("host-hidden", "secret-host", McpAccessLevel::Hidden);
    hidden.group_path = Some("prod/web".to_string());
    fake.add_host(hidden);
    let mut other = test_host("host-db", "prod-db", McpAccessLevel::Confirm);
    other.group_path = Some("prod/db".to_string());
    fake.add_host(other);
    let result = call(
        &fake,
        "run_command_many",
        json!({ "group": "prod/web", "command": "uptime" }),
    )
    .await
    .expect("group batch succeeds");
    let structured = result.structured_content.expect("structured");
    let rows = structured["results"].as_array().expect("results array");
    assert_eq!(rows.len(), 2);
    assert_eq!(structured["summary"]["succeeded"], 2);
    let serialized = structured.to_string();
    assert!(!serialized.contains("secret-host"));
    assert!(!serialized.contains("host-hidden"));
    assert!(!serialized.contains("host-db"));
    assert!(!result.content[0].text.contains("secret-host"));
    let auth_hosts: Vec<Option<String>> = fake
        .authorize_calls()
        .into_iter()
        .map(|call| call.host_id)
        .collect();
    assert_eq!(
        auth_hosts,
        vec![Some("host-1".to_string()), Some("host-2".to_string())]
    );
    assert_eq!(fake.audit_records().len(), 2);

    let missing = call(
        &fake,
        "run_command_many",
        json!({ "group": "no/such/group", "command": "uptime" }),
    )
    .await
    .expect_err("empty group is a tool error");
    match missing {
        ToolCallError::ToolError(message) => assert!(message.contains("no/such/group")),
        other => panic!("expected tool error, got {other:?}"),
    }
}

#[tokio::test]
async fn run_command_many_executes_concurrently_up_to_max_concurrency() {
    let fake = FakeBackend::new();
    for index in 1..=3 {
        fake.add_host(test_host(
            &format!("host-{index}"),
            &format!("prod-web-{index}"),
            McpAccessLevel::Confirm,
        ));
    }
    fake.set_hold_run_command(true);
    let fake_for_task = fake.clone();
    let task = tokio::spawn(async move {
        call(
            &fake_for_task,
            "run_command_many",
            json!({
                "hosts": ["host-1", "host-2", "host-3"],
                "command": "sleep 60",
                "max_concurrency": 2
            }),
        )
        .await
    });
    assert!(
        crate::backend::fake::support::wait_until(
            || fake.started_run_commands() == 2,
            std::time::Duration::from_secs(2)
        )
        .await,
        "two commands did not start concurrently"
    );
    tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    assert_eq!(fake.started_run_commands(), 2);
    assert_eq!(fake.max_active_run_commands(), 2);
    fake.release_run_commands();
    let result = task
        .await
        .expect("task joins")
        .expect("concurrent batch succeeds");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["summary"]["succeeded"], 3);
    assert_eq!(fake.started_run_commands(), 3);
    assert_eq!(fake.max_active_run_commands(), 2);
}

#[tokio::test]
async fn search_session_logs_validates_arguments_and_returns_matches() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::ReadOnly));
    assert_invalid_params(call(&fake, "search_session_logs", json!({})).await, "query");
    assert_invalid_params(
        call(&fake, "search_session_logs", json!({ "query": "   " })).await,
        "query",
    );
    for arguments in [
        json!({ "query": "needle", "max_matches": 0 }),
        json!({ "query": "needle", "max_matches": 201 }),
        json!({ "query": "needle", "context_lines": 6 }),
    ] {
        assert!(
            call(&fake, "search_session_logs", arguments).await.is_err(),
            "out-of-range search argument should fail validation"
        );
    }
    assert!(fake.authorize_calls().is_empty());

    fake.set_session_log_search_outcome(tterm_core::session_log::search::SessionLogSearchOutcome {
        matches: vec![tterm_core::session_log::search::SessionLogMatch {
            session_id: "log-1".to_string(),
            session_type: "ssh".to_string(),
            profile: "prod".to_string(),
            host: "prod-web-1".to_string(),
            port: Some(22),
            username: Some("deploy".to_string()),
            started_at_ms: 1_700_000_000_000,
            line_number: 3,
            line: "error needle line".to_string(),
            before: vec!["before".to_string()],
            after: vec!["after".to_string()],
        }],
        searched_sessions: 2,
        truncated: true,
    });
    let result = call(
        &fake,
        "search_session_logs",
        json!({
            "query": "needle",
            "host": "host-1",
            "session_id": "log-1",
            "case_sensitive": true,
            "max_matches": 10,
            "context_lines": 2
        }),
    )
    .await
    .expect("search succeeds");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["matches"][0]["session_id"], "log-1");
    assert_eq!(structured["matches"][0]["line"], "error needle line");
    assert_eq!(structured["matches"][0]["line_number"], 3);
    assert_eq!(structured["searched_sessions"], 2);
    assert_eq!(structured["truncated"], true);
    let text = &result.content[0].text;
    assert!(text.contains("(untrusted terminal log output)"), "{text}");
    assert!(text.contains("error needle line"), "{text}");

    let auth_calls = fake.authorize_calls();
    assert_eq!(auth_calls.len(), 1);
    assert_eq!(auth_calls[0].tool_name, "search_session_logs");
    assert_eq!(auth_calls[0].tool_class, ToolClass::SessionRead);
    assert_eq!(auth_calls[0].host_id.as_deref(), Some("host-1"));
    assert_eq!(auth_calls[0].host_name.as_deref(), Some("prod-web-1"));
    let requests = fake.session_log_search_requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].query, "needle");
    assert_eq!(requests[0].host_id.as_deref(), Some("host-1"));
    assert_eq!(requests[0].session_id.as_deref(), Some("log-1"));
    assert!(requests[0].case_sensitive);
    assert_eq!(requests[0].max_matches, 10);
    assert_eq!(requests[0].context_lines, 2);
}

#[tokio::test]
async fn search_session_logs_authorizes_session_read_and_rejects_hidden_hosts() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::ReadOnly));
    fake.add_host(test_host(
        "host-hidden",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    let result = call(&fake, "search_session_logs", json!({ "query": "needle" }))
        .await
        .expect("headless search succeeds");
    let structured = result.structured_content.expect("structured");
    assert_eq!(structured["matches"], json!([]));
    assert_eq!(structured["searched_sessions"], 0);
    assert_eq!(structured["truncated"], false);
    assert!(
        result.content[0]
            .text
            .contains("(untrusted terminal log output)")
    );
    let auth_calls = fake.authorize_calls();
    assert_eq!(auth_calls.len(), 1);
    assert_eq!(auth_calls[0].tool_name, "search_session_logs");
    assert_eq!(auth_calls[0].tool_class, ToolClass::SessionRead);
    assert!(auth_calls[0].host_id.is_none());
    let requests = fake.session_log_search_requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].host_id.is_none());
    assert_eq!(requests[0].max_matches, 50);
    assert_eq!(requests[0].context_lines, 1);
    assert!(!requests[0].case_sensitive);

    let error = call(
        &fake,
        "search_session_logs",
        json!({ "query": "needle", "host": "secret-host" }),
    )
    .await
    .expect_err("hidden host is rejected");
    match error {
        ToolCallError::ToolError(message) => {
            assert!(message.contains("secret-host"), "{message}");
        }
        other => panic!("expected tool error, got {other:?}"),
    }
    assert_eq!(fake.authorize_calls().len(), 1);
    assert_eq!(fake.session_log_search_requests().len(), 1);

    fake.set_authorization(Authorization::Deny(
        "The user denied this search.".to_string(),
    ));
    let error = call(&fake, "search_session_logs", json!({ "query": "needle" }))
        .await
        .expect_err("denied search is a tool error");
    assert_eq!(
        error,
        ToolCallError::ToolError("The user denied this search.".to_string())
    );
    assert_eq!(fake.session_log_search_requests().len(), 1);

    fake.set_authorization(Authorization::Allow { approved: false });
    fake.set_session_log_search_error(Some("backend failure".to_string()));
    let error = call(&fake, "search_session_logs", json!({ "query": "needle" }))
        .await
        .expect_err("backend error is a tool error");
    assert_eq!(
        error,
        ToolCallError::ToolError("backend failure".to_string())
    );
}

#[tokio::test]
async fn disabled_sftp_never_prepares_a_preview() {
    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        sftp: false,
        ..Default::default()
    });
    for name in ["sftp_write", "sftp_upload", "sftp_download"] {
        let args = json!({"host":"host-1","path":"/path","content":"text","local_path":"/local","remote_path":"/remote"});
        assert!(call(&fake, name, args).await.is_err());
    }
    assert!(fake.sftp_prepare_write_requests().is_empty());
    assert!(fake.sftp_prepare_download_requests().is_empty());
    assert!(fake.sftp_prepare_upload_requests().is_empty());
    assert!(fake.authorize_calls().is_empty());
    assert!(
        fake.audit_records()
            .iter()
            .all(|r| r.authorization == AuditAuthorization::Denied)
    );
}

#[tokio::test]
async fn batch_rechecks_policy_after_waiting_for_a_slot() {
    let fake = basic_fake();
    fake.add_host(test_host("host-2", "dev", McpAccessLevel::Confirm));
    fake.set_hold_run_command(true);
    let worker = fake.clone();
    let task = tokio::spawn(async move {
        call(
            &worker,
            "run_command_many",
            json!({"hosts":["host-1","host-2"],"command":"uptime","max_concurrency":1}),
        )
        .await
    });
    assert!(
        crate::backend::fake::support::wait_until(
            || fake.started_run_commands() == 1,
            std::time::Duration::from_secs(2)
        )
        .await
    );
    assert_eq!(fake.authorize_calls().len(), 2);
    fake.set_capabilities(CapabilityToggles {
        exec: false,
        ..Default::default()
    });
    fake.release_run_commands();
    let result = task.await.unwrap().unwrap().structured_content.unwrap();
    assert_eq!(result["summary"]["denied"], 1);
    assert_eq!(fake.started_run_commands(), 1);
    assert!(
        fake.audit_records()
            .iter()
            .any(|record| record.result == AuditResult::Denied)
    );
}
