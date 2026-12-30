use std::sync::Arc;

use serde_json::{Value, json};
use tterm_core::command_library::models::SavedCommand;
use tterm_core::mcp::audit::{AuditAuthorization, AuditResult};
use tterm_core::mcp::{McpAccessLevel, ToolClass};

use super::*;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
use crate::backend::{Authorization, CancelToken, ConnectionInfo, McpBackend};
use crate::tools::hosts::unavailable_host_message;
use crate::tools::metrics::{HostMetrics, MemoryMetrics};
use crate::tools::sessions::{ReadSessionMode, SessionSummary, SessionText};

fn basic_fake() -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake
}

async fn read(fake: &FakeBackend, uri: &str) -> Result<Value, RpcError> {
    let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
    read_resource(
        &backend,
        Some(&json!({ "uri": uri })),
        &ConnectionInfo::default(),
        CancelToken::new(),
        "call-1",
    )
    .await
}

fn saved_snippet(id: &str, name: &str) -> SavedCommand {
    SavedCommand {
        id: id.to_string(),
        name: name.to_string(),
        command_text: "uptime".to_string(),
        description: format!("{name} description"),
        scope_type: "global".to_string(),
        scope_id: None,
        shell_type: "any".to_string(),
        platform: "any".to_string(),
        is_favorite: false,
        confirm_before_run: false,
        sort_order: 0,
        use_count: 0,
        last_used_at: None,
        created_at: 1,
        updated_at: 1,
        tags: vec!["ops".to_string()],
        variables: Vec::new(),
    }
}

fn ssh_session(id: &str, host_id: &str) -> SessionSummary {
    SessionSummary {
        id: id.to_string(),
        title: "shell".to_string(),
        kind: "ssh".to_string(),
        host_id: Some(host_id.to_string()),
        ..SessionSummary::default()
    }
}

#[test]
fn static_resources_and_templates_have_stable_definitions() {
    let resources = static_resources();
    assert_eq!(resources.len(), 2);
    assert_eq!(resources[0]["uri"], "tterm://hosts");
    assert_eq!(resources[0]["name"], "hosts");
    assert_eq!(resources[0]["title"], "Granted SSH Hosts");
    assert_eq!(resources[0]["mimeType"], "application/json");
    assert!(
        resources[0]["description"]
            .as_str()
            .is_some_and(|text| text.contains("hidden"))
    );
    assert_eq!(resources[1]["uri"], "tterm://snippets");
    assert_eq!(resources[1]["name"], "snippets");
    assert_eq!(resources[1]["title"], "MCP-Enabled Command Snippets");
    assert_eq!(resources[1]["mimeType"], "application/json");
    assert!(
        resources[1]["description"]
            .as_str()
            .is_some_and(|text| text.contains("marked"))
    );

    let templates = resource_templates();
    assert_eq!(templates.len(), 2);
    assert_eq!(templates[0]["uriTemplate"], "tterm://hosts/{id}/metrics");
    assert_eq!(templates[0]["name"], "host-metrics");
    assert_eq!(templates[0]["mimeType"], "application/json");
    assert_eq!(templates[1]["uriTemplate"], "tterm://sessions/{id}/screen");
    assert_eq!(templates[1]["name"], "session-screen");
    assert_eq!(templates[1]["mimeType"], "text/plain");
}

#[tokio::test]
async fn hosts_resource_returns_only_granted_hosts_and_records_audit() {
    let fake = basic_fake();
    fake.add_host(test_host(
        "host-hidden",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    let result = read(&fake, "tterm://hosts").await.expect("hosts resource");
    let content = &result["contents"][0];
    assert_eq!(content["uri"], "tterm://hosts");
    assert_eq!(content["mimeType"], "application/json");
    let parsed: Value =
        serde_json::from_str(content["text"].as_str().expect("text content")).expect("json text");
    let hosts = parsed["hosts"].as_array().expect("hosts array");
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0]["id"], "host-1");
    assert!(
        !content["text"]
            .as_str()
            .expect("text")
            .contains("secret-host")
    );

    let auth = fake.authorize_calls();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].tool_name, "list_hosts");
    assert_eq!(auth[0].tool_class, ToolClass::Inventory);
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].tool, "list_hosts");
    assert_eq!(records[0].result, AuditResult::Success);
}

#[tokio::test]
async fn snippets_resource_returns_only_mcp_enabled_snippets_and_records_audit() {
    let fake = basic_fake();
    fake.add_snippet(saved_snippet("snippet-1", "uptime"));
    fake.add_snippet(saved_snippet("snippet-2", "private"));
    fake.set_enabled_snippets(vec!["snippet-1".to_string()]);
    let result = read(&fake, "tterm://snippets")
        .await
        .expect("snippets resource");
    let content = &result["contents"][0];
    assert_eq!(content["uri"], "tterm://snippets");
    assert_eq!(content["mimeType"], "application/json");
    let parsed: Value =
        serde_json::from_str(content["text"].as_str().expect("text content")).expect("json text");
    let snippets = parsed["snippets"].as_array().expect("snippets array");
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0]["id"], "snippet-1");
    assert!(!content["text"].as_str().expect("text").contains("private"));

    let auth = fake.authorize_calls();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].tool_name, "list_snippets");
    assert_eq!(auth[0].tool_class, ToolClass::Read);
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].tool, "list_snippets");
    assert_eq!(records[0].result, AuditResult::Success);
}

#[tokio::test]
async fn metrics_resource_authorizes_and_returns_json_snapshot() {
    let fake = basic_fake();
    fake.set_metrics(HostMetrics {
        memory: MemoryMetrics {
            total_bytes: 1024,
            used_bytes: 512,
            available_bytes: 512,
        },
        ..HostMetrics::default()
    });
    let result = read(&fake, "tterm://hosts/host-1/metrics")
        .await
        .expect("metrics resource");
    let content = &result["contents"][0];
    assert_eq!(content["uri"], "tterm://hosts/host-1/metrics");
    assert_eq!(content["mimeType"], "application/json");
    let parsed: Value =
        serde_json::from_str(content["text"].as_str().expect("text content")).expect("json text");
    assert_eq!(parsed["memory"]["total_bytes"], 1024);

    let auth = fake.authorize_calls();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].tool_name, "host_metrics");
    assert_eq!(auth[0].tool_class, ToolClass::Read);
    assert_eq!(auth[0].host_id.as_deref(), Some("host-1"));
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].tool, "host_metrics");
    assert_eq!(records[0].host_id.as_deref(), Some("host-1"));
    assert_eq!(records[0].result, AuditResult::Success);
}

#[tokio::test]
async fn metrics_resource_hides_unauthorized_hosts_without_authorizing_or_leaking() {
    let fake = basic_fake();
    fake.add_host(test_host(
        "host-secret",
        "secret-host",
        McpAccessLevel::Hidden,
    ));
    let hidden = read(&fake, "tterm://hosts/host-secret/metrics")
        .await
        .expect_err("hidden host must not be readable");
    assert_eq!(hidden.code, -32000);
    assert_eq!(hidden.message, unavailable_host_message("host-secret"));
    assert!(!hidden.message.contains("hidden"));
    assert!(!hidden.message.contains("secret-host"));

    let missing = read(&fake, "tterm://hosts/missing-host/metrics")
        .await
        .expect_err("missing host must not be readable");
    assert_eq!(missing.code, hidden.code);
    assert_eq!(missing.message, unavailable_host_message("missing-host"));
    assert!(fake.authorize_calls().is_empty());
    let records = fake.audit_records();
    assert_eq!(records.len(), 2);
    for record in records {
        assert_eq!(record.tool, "host_metrics");
        assert_eq!(record.result, AuditResult::Failure);
    }
}

#[tokio::test]
async fn session_screen_requires_session_read_approval_and_returns_plain_text() {
    let fake = basic_fake();
    fake.set_sessions(vec![ssh_session("tab-1", "host-1")]);
    fake.set_session_text(SessionText {
        session_id: "tab-1".to_string(),
        mode: ReadSessionMode::Screen,
        fell_back_to_screen: false,
        text: "screen output".to_string(),
    });
    fake.set_authorization(Authorization::Deny(
        "The user denied this session read.".to_string(),
    ));
    let denied = read(&fake, "tterm://sessions/tab-1/screen")
        .await
        .expect_err("session read must be denied");
    assert_eq!(denied.code, -32000);
    assert!(denied.message.contains("denied"));
    let auth = fake.authorize_calls();
    assert_eq!(auth.len(), 1);
    assert_eq!(auth[0].tool_name, "read_session");
    assert_eq!(auth[0].tool_class, ToolClass::SessionRead);
    assert_eq!(auth[0].host_id.as_deref(), Some("host-1"));
    let records = fake.audit_records();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].result, AuditResult::Denied);
    assert_eq!(records[0].authorization, AuditAuthorization::Denied);

    fake.set_authorization(Authorization::Allow { approved: true });
    let result = read(&fake, "tterm://sessions/tab-1/screen")
        .await
        .expect("approved session read");
    let content = &result["contents"][0];
    assert_eq!(content["uri"], "tterm://sessions/tab-1/screen");
    assert_eq!(content["mimeType"], "text/plain");
    assert_eq!(content["text"], "screen output");
    let records = fake.audit_records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[1].tool, "read_session");
    assert_eq!(records[1].result, AuditResult::Success);
    assert_eq!(
        records[1].authorization,
        AuditAuthorization::AllowedAfterApproval
    );
}

#[tokio::test]
async fn resource_uri_validation_and_errors() {
    let fake = basic_fake();
    let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
    let connection = ConnectionInfo::default();
    for params in [
        None,
        Some(json!({})),
        Some(json!({ "uri": 7 })),
        Some(json!({ "uri": "" })),
        Some(json!("not-an-object")),
    ] {
        let error = read_resource(
            &backend,
            params.as_ref(),
            &connection,
            CancelToken::new(),
            "call-1",
        )
        .await
        .expect_err("invalid params must fail");
        assert_eq!(error.code, -32602);
    }

    let unknown = read(&fake, "tterm://unknown")
        .await
        .expect_err("unknown resource");
    assert_eq!(unknown.code, -32002);
    assert_eq!(unknown.message, "Resource not found: tterm://unknown");

    for uri in [
        "tterm://hosts//metrics",
        "tterm://hosts/host%2F1/metrics",
        "tterm://hosts/host%00/metrics",
        "tterm://hosts/host%ZZ/metrics",
        "tterm://sessions//screen",
        "tterm://sessions/tab%2F1/screen",
    ] {
        let error = read(&fake, uri).await.expect_err("invalid id must fail");
        assert_eq!(error.code, -32602, "{uri}: {}", error.message);
    }
    assert!(fake.authorize_calls().is_empty());
    assert!(fake.audit_records().is_empty());

    let encoded = read(&fake, "tterm://hosts/host%2D1/metrics")
        .await
        .expect("percent-encoded id decodes");
    let parsed: Value = serde_json::from_str(
        encoded["contents"][0]["text"]
            .as_str()
            .expect("text content"),
    )
    .expect("json text");
    assert!(parsed.is_object());
}
