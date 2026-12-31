use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::{ALL_TOOL_NAMES, CapabilityToggles, McpAccessLevel, UI_HANDOFF_TOOL_NAMES};

use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::{test_host, wait_until};
use crate::backend::{Authorization, ConnectionInfo, McpBackend};
use crate::protocol::PROTOCOL_VERSION_MODERN;
use crate::protocol::jsonrpc;
use crate::test_support::{TestConnection, call_request, initialize_request, modern_meta};
use crate::tools::sessions::{ReadSessionMode, SessionSummary, SessionText};

use super::connection::{LogLevel, SharedConnection};
use super::dispatch;

fn basic_fake() -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake
}

async fn initialize_legacy(conn: &mut TestConnection) {
    conn.send(initialize_request(100, "2025-06-18")).await;
    let response = conn.recv().await;
    assert_eq!(response["id"], 100);
    assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
    conn.send(json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    }))
    .await;
}

#[tokio::test]
async fn legacy_initialize_initialized_list_and_call() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(initialize_request(1, "2025-06-18")).await;
    let init = conn.recv().await;
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"].get("resultType").is_none());
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    assert!(init["result"]["capabilities"]["logging"].is_object());
    conn.send(json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    }))
    .await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    assert_eq!(list["id"], 2);
    assert!(list["result"].get("resultType").is_none());
    let names = tool_names(&list);
    assert_eq!(names.len(), ALL_TOOL_NAMES.len());
    for expected in ALL_TOOL_NAMES {
        let expected = expected.to_string();
        assert!(
            names.iter().any(|name| name == &expected),
            "missing {expected}"
        );
    }
    conn.send(call_request(3, "list_hosts", json!({}), None))
        .await;
    let call = conn.recv().await;
    assert_eq!(call["id"], 3);
    assert!(call["result"].get("isError").is_none());
    assert!(
        call["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
    assert_eq!(
        call["result"]["structuredContent"]["hosts"][0]["name"],
        "prod-web-1"
    );
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn modern_discover_list_and_call_include_result_type() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let discover = conn.recv().await;
    assert_eq!(discover["id"], 1);
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(
        discover["result"]["supportedVersions"][0],
        PROTOCOL_VERSION_MODERN
    );
    assert_eq!(
        discover["result"]["capabilities"]["tools"]["listChanged"],
        true
    );
    assert_eq!(discover["result"]["ttlMs"], 0);
    assert_eq!(discover["result"]["cacheScope"], "private");
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let list = conn.recv().await;
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["resultType"], "complete");
    assert_eq!(list["result"]["ttlMs"], 0);
    assert_eq!(list["result"]["cacheScope"], "private");
    assert!(
        list["result"]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );
    conn.send(call_request(
        3,
        "list_hosts",
        json!({}),
        Some(modern_meta()),
    ))
    .await;
    let call = conn.recv().await;
    assert_eq!(call["id"], 3);
    assert_eq!(call["result"]["resultType"], "complete");
    assert_eq!(
        call["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    assert!(call["result"]["content"][0]["text"].is_string());
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "ping",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let ping = conn.recv().await;
    assert_eq!(ping["id"], 4);
    assert_eq!(ping["result"]["resultType"], "complete");
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn unsupported_modern_version_returns_minus_32022() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    let mut meta = modern_meta();
    meta["io.modelcontextprotocol/protocolVersion"] = json!("2099-01-01");
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": meta }
    }))
    .await;
    let response = conn.recv().await;
    assert_eq!(response["error"]["code"], -32022);
    assert_eq!(response["error"]["data"]["requested"], "2099-01-01");
    assert!(
        response["error"]["data"]["supported"]
            .as_array()
            .is_some_and(|supported| supported.iter().any(|value| value == "2026-07-28"))
    );
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn request_without_era_names_supported_versions() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .await;
    let response = conn.recv().await;
    assert_eq!(response["error"]["code"], -32600);
    let message = response["error"]["message"]
        .as_str()
        .expect("error message");
    assert!(message.contains("2026-07-28"), "{message}");
    assert!(message.contains("2025-11-25"), "{message}");
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    let ping = conn.recv().await;
    assert_eq!(ping["id"], 2);
    assert_eq!(ping["result"], json!({}));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn legacy_ping_and_logging_set_level_succeed() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    let ping = conn.recv().await;
    assert_eq!(ping["result"], json!({}));
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "logging/setLevel",
        "params": { "level": "info" }
    }))
    .await;
    let logging = conn.recv().await;
    assert_eq!(logging["id"], 3);
    assert_eq!(logging["result"], json!({}));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_run_command_when_exec_is_off() {
    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(!names.iter().any(|name| name == "run_command"));
    assert!(names.iter().any(|name| name == "sftp_list"));
    assert!(names.iter().any(|name| name == "list_hosts"));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_changed_is_emitted_when_the_list_changes() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let first = conn.recv().await;
    assert!(tool_names(&first).iter().any(|name| name == "run_command"));
    fake.set_capabilities(CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    });
    conn.send(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }))
        .await;
    let notification = conn.recv().await;
    assert_eq!(notification["method"], "notifications/tools/list_changed");
    let second = conn.recv().await;
    assert_eq!(second["id"], 3);
    assert!(!tool_names(&second).iter().any(|name| name == "run_command"));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn unknown_tool_and_missing_command_are_protocol_errors() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(call_request(2, "does_not_exist", json!({}), None))
        .await;
    let unknown = conn.recv().await;
    assert_eq!(unknown["id"], 2);
    assert_eq!(unknown["error"]["code"], -32602);
    conn.send(call_request(
        3,
        "run_command",
        json!({ "host": "prod-web-1" }),
        None,
    ))
    .await;
    let missing = conn.recv().await;
    assert_eq!(missing["id"], 3);
    assert_eq!(missing["error"]["code"], -32602);
    assert!(
        missing["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("command"))
    );
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn backend_deny_becomes_tool_error() {
    let fake = basic_fake();
    let deny_message = "The user declined this operation in tTerm.";
    fake.set_authorization(Authorization::Deny(deny_message.to_string()));
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(call_request(2, "list_hosts", json!({}), None))
        .await;
    let response = conn.recv().await;
    assert_eq!(response["id"], 2);
    assert!(response.get("error").is_none());
    assert_eq!(response["result"]["isError"], true);
    assert_eq!(response["result"]["content"][0]["text"], deny_message);
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn cancellation_stops_an_in_flight_run_command_without_a_late_response() {
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(call_request(
        2,
        "run_command",
        json!({ "host": "prod-web-1", "command": "sleep 60" }),
        None,
    ))
    .await;
    assert!(
        wait_until(|| fake.started_run_commands() == 1, Duration::from_secs(2)).await,
        "fake command never started"
    );
    conn.send(json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": 2, "reason": "test" }
    }))
    .await;
    assert!(
        wait_until(
            || fake.cancelled_run_commands() == 1,
            Duration::from_secs(2)
        )
        .await,
        "fake command never saw cancellation"
    );
    conn.send(json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }))
        .await;
    let next = conn.recv().await;
    assert_eq!(next["id"], 3, "cancelled call sent a late response: {next}");
    assert!(conn.try_recv(Duration::from_millis(100)).await.is_none());
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn fifth_concurrent_call_waits_for_a_permit() {
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let limits = McpLimits {
        max_concurrent_calls_per_client: 4,
        ..McpLimits::default()
    };
    let mut conn = TestConnection::start(fake.clone(), limits).await;
    initialize_legacy(&mut conn).await;
    for id in 1..=5 {
        conn.send(call_request(
            id,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    }
    assert!(
        wait_until(|| fake.started_run_commands() == 4, Duration::from_secs(2)).await,
        "four calls did not start"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(fake.started_run_commands(), 4, "fifth call started early");
    assert_eq!(fake.max_active_run_commands(), 4);
    fake.release_run_commands();
    let mut ids = Vec::new();
    while ids.len() < 5 {
        let message = conn.recv().await;
        let id = message["id"].as_u64().expect("response id");
        assert!(
            message.get("error").is_none(),
            "unexpected error: {message}"
        );
        ids.push(id);
    }
    ids.sort_unstable();
    assert_eq!(ids, vec![1, 2, 3, 4, 5]);
    assert_eq!(fake.started_run_commands(), 5);
    assert_eq!(fake.max_active_run_commands(), 4);
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn rate_limit_returns_tool_error() {
    let fake = basic_fake();
    let limits = McpLimits {
        max_calls_per_minute: 1,
        ..McpLimits::default()
    };
    let mut conn = TestConnection::start(fake, limits).await;
    initialize_legacy(&mut conn).await;
    conn.send(call_request(2, "list_hosts", json!({}), None))
        .await;
    let first = conn.recv().await;
    assert_eq!(
        first["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    conn.send(call_request(3, "list_hosts", json!({}), None))
        .await;
    let second = conn.recv().await;
    assert_eq!(second["id"], 3);
    assert_eq!(second["result"]["isError"], true);
    assert_eq!(
        second["result"]["content"][0]["text"],
        "Too many calls; try again shortly."
    );
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn oversized_line_is_rejected_and_connection_continues() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    let huge = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{{\"pad\":\"{}\"}}}}",
        "x".repeat(crate::protocol::MAX_LINE_BYTES + 32)
    );
    conn.send_raw(&huge).await;
    let error = conn.recv().await;
    assert_eq!(error["error"]["code"], -32600);
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    let ping = conn.recv().await;
    assert_eq!(ping["id"], 2);
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn server_struct_serves_a_connection() {
    use crate::server::McpServer;
    use std::sync::Arc;
    let fake = basic_fake();
    let backend: Arc<dyn crate::backend::McpBackend> = Arc::new(fake);
    let server = McpServer::new(backend, McpLimits::default());
    let (client, server_stream) = tokio::io::duplex(64 * 1024);
    let (client_read, mut client_write) = tokio::io::split(client);
    let (server_read, server_write) = tokio::io::split(server_stream);
    let task = tokio::spawn(async move {
        server
            .serve_connection(tokio::io::BufReader::new(server_read), server_write)
            .await
    });
    let line = serde_json::to_string(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "ping"
    }))
    .expect("request json");
    tokio::io::AsyncWriteExt::write_all(&mut client_write, line.as_bytes())
        .await
        .expect("write");
    tokio::io::AsyncWriteExt::write_all(&mut client_write, b"\n")
        .await
        .expect("write");
    let mut reader = tokio::io::BufReader::new(client_read);
    let mut response = String::new();
    tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut response)
        .await
        .expect("read");
    let value: Value = serde_json::from_str(&response).expect("response json");
    assert_eq!(value["result"], json!({}));
    tokio::io::AsyncWriteExt::shutdown(&mut client_write)
        .await
        .expect("shutdown");
    task.await.expect("task").expect("server result");
}

fn tool_names(response: &Value) -> Vec<String> {
    response["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect()
}

#[tokio::test]
async fn tools_list_hides_write_tools_for_read_only_hosts_and_when_sftp_is_off() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::ReadOnly));
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(names.iter().any(|name| name == "sftp_read"));
    for hidden in [
        "sftp_write",
        "sftp_mkdir",
        "sftp_remove",
        "sftp_rename",
        "sftp_download",
        "sftp_upload",
        "start_tunnel",
        "stop_tunnel",
    ] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(names.iter().any(|name| name == "run_command"));
    for hidden in [
        "sftp_list",
        "sftp_read",
        "sftp_write",
        "sftp_mkdir",
        "sftp_remove",
        "sftp_rename",
        "sftp_download",
        "sftp_upload",
    ] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_tunnel_writes_without_a_write_grant_or_when_tunnels_are_off() {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::ReadOnly));
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for hidden in ["start_tunnel", "stop_tunnel"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = FakeBackend::new();
    fake.set_tunnels(vec![crate::tools::tunnels::TunnelSummary {
        id: "tunnel-1".to_string(),
        name: "db".to_string(),
        kind: "local".to_string(),
        running: false,
        bind_address: Some("127.0.0.1".to_string()),
        bind_port: Some(5432),
        target_host: Some("db.internal".to_string()),
        target_port: Some(5432),
        host_id: Some("host-1".to_string()),
        bytes_in: None,
        bytes_out: None,
    }]);
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake.set_capabilities(CapabilityToggles {
        tunnels: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for hidden in ["list_tunnels", "start_tunnel", "stop_tunnel"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_tunnel_writes_when_no_host_is_visible() {
    let fake = FakeBackend::new();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(names.iter().any(|name| name == "list_tunnels"));
    for hidden in ["start_tunnel", "stop_tunnel"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_includes_ui_handoff_and_hides_it_when_off_or_no_host_is_visible() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(names.iter().any(|name| name == tool), "{tool} missing");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        ui_handoff: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(!names.iter().any(|name| name == tool), "{tool} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = FakeBackend::new();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(!names.iter().any(|name| name == tool), "{tool} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_local_transfers_without_allowed_paths_or_write_access() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for tool in ["sftp_download", "sftp_upload"] {
        assert!(names.iter().any(|name| name == tool), "{tool} missing");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = basic_fake();
    fake.set_local_transfers_enabled(false);
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for hidden in ["sftp_download", "sftp_upload"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    assert!(names.iter().any(|name| name == "sftp_write"));
    conn.finish().await.expect("server finishes cleanly");

    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::ReadOnly));
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(names.iter().any(|name| name == "sftp_read"));
    for hidden in ["sftp_download", "sftp_upload"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");

    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for hidden in ["sftp_download", "sftp_upload"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_run_command_many_when_exec_is_off() {
    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    assert!(!names.iter().any(|name| name == "run_command_many"));
    assert!(!names.iter().any(|name| name == "run_command"));
    assert!(names.iter().any(|name| name == "sftp_list"));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn tools_list_hides_search_session_logs_when_sessions_are_off() {
    let fake = basic_fake();
    fake.set_capabilities(CapabilityToggles {
        sessions: false,
        ..CapabilityToggles::default()
    });
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    conn.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = conn.recv().await;
    let names = tool_names(&list);
    for hidden in ["search_session_logs", "list_sessions", "read_session"] {
        assert!(!names.iter().any(|name| name == hidden), "{hidden} leaked");
    }
    assert!(names.iter().any(|name| name == "run_command"));
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn legacy_initialize_and_modern_discover_declare_resources_and_prompts() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    conn.send(initialize_request(1, "2025-11-25")).await;
    let init = conn.recv().await;
    let legacy = &init["result"]["capabilities"];
    assert_eq!(legacy["tools"]["listChanged"], true);
    assert_eq!(legacy["resources"]["subscribe"], true);
    assert_eq!(legacy["resources"]["listChanged"], false);
    assert_eq!(legacy["prompts"]["listChanged"], false);
    assert!(legacy["logging"].is_object());
    conn.finish().await.expect("server finishes cleanly");

    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let discover = conn.recv().await;
    let modern = &discover["result"]["capabilities"];
    assert_eq!(modern["tools"]["listChanged"], true);
    assert_eq!(modern["resources"]["subscribe"], true);
    assert_eq!(modern["resources"]["listChanged"], false);
    assert_eq!(modern["prompts"]["listChanged"], false);
    assert!(modern["logging"].is_object());
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn resource_and_prompt_lists_follow_the_protocol_era() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    for (id, method, field) in [
        (10, "resources/list", "resources"),
        (11, "resources/templates/list", "resourceTemplates"),
        (12, "prompts/list", "prompts"),
    ] {
        conn.send(json!({ "jsonrpc": "2.0", "id": id, "method": method }))
            .await;
        let response = conn.recv().await;
        assert_eq!(response["id"], id);
        assert!(response["result"].get("resultType").is_none());
        assert!(response["result"].get("ttlMs").is_none());
        assert!(response["result"].get("cacheScope").is_none());
        assert!(
            response["result"][field]
                .as_array()
                .is_some_and(|items| !items.is_empty()),
            "{method}"
        );
    }
    conn.finish().await.expect("server finishes cleanly");

    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let discover = conn.recv().await;
    assert_eq!(discover["result"]["resultType"], "complete");
    for (id, method, field) in [
        (2, "resources/list", "resources"),
        (3, "resources/templates/list", "resourceTemplates"),
        (4, "prompts/list", "prompts"),
    ] {
        conn.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": { "_meta": modern_meta() }
        }))
        .await;
        let response = conn.recv().await;
        assert_eq!(response["id"], id);
        assert_eq!(response["result"]["resultType"], "complete");
        assert_eq!(response["result"]["ttlMs"], 0);
        assert_eq!(response["result"]["cacheScope"], "private");
        assert!(
            response["result"][field]
                .as_array()
                .is_some_and(|items| !items.is_empty()),
            "{method}"
        );
    }
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn modern_resources_read_and_prompts_get_include_result_type() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "resources/read",
        "params": {
            "uri": "tterm://hosts",
            "_meta": modern_meta()
        }
    }))
    .await;
    let read = conn.recv().await;
    assert_eq!(read["id"], 1);
    assert_eq!(read["result"]["resultType"], "complete");
    assert_eq!(read["result"]["contents"][0]["uri"], "tterm://hosts");
    let text = read["result"]["contents"][0]["text"]
        .as_str()
        .expect("resource text");
    assert!(text.contains("prod-web-1"), "{text}");

    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "prompts/get",
        "params": {
            "name": "check_service_health",
            "arguments": { "host": "prod-web-1", "service": "sshd" },
            "_meta": modern_meta()
        }
    }))
    .await;
    let prompt = conn.recv().await;
    assert_eq!(prompt["id"], 2);
    assert_eq!(prompt["result"]["resultType"], "complete");
    assert_eq!(prompt["result"]["messages"][0]["role"], "user");
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn resources_read_errors_are_reported_without_result_type() {
    let fake = basic_fake();
    let mut conn = TestConnection::start(fake, McpLimits::default()).await;
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "resources/read",
        "params": {
            "uri": "tterm://missing",
            "_meta": modern_meta()
        }
    }))
    .await;
    let unknown = conn.recv().await;
    assert_eq!(unknown["error"]["code"], -32002);

    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "resources/read",
        "params": { "_meta": modern_meta() }
    }))
    .await;
    let missing = conn.recv().await;
    assert_eq!(missing["error"]["code"], -32602);
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn logging_set_level_rejects_invalid_levels_and_filters_logs() {
    let fake = basic_fake();
    let backend: Arc<dyn McpBackend> = Arc::new(fake);
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let shared = Arc::new(SharedConnection::new_with_info(
        backend,
        McpLimits::default(),
        sender,
        ConnectionInfo::default(),
        None,
        None,
    ));
    shared.set_legacy_connection("2025-06-18", None, None);
    let mut tasks = tokio::task::JoinSet::new();
    let invalid = jsonrpc::parse_message_value(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "logging/setLevel",
        "params": { "level": "verbose" }
    }))
    .expect("valid request");
    dispatch::handle_message(&shared, invalid, &mut tasks);
    let rejected = receiver.recv().await.expect("error response");
    assert_eq!(rejected["id"], 1);
    assert_eq!(rejected["error"]["code"], -32602);

    let accepted = jsonrpc::parse_message_value(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "logging/setLevel",
        "params": { "level": "warning" }
    }))
    .expect("valid request");
    dispatch::handle_message(&shared, accepted, &mut tasks);
    let response = receiver.recv().await.expect("success response");
    assert_eq!(response["id"], 2);
    assert_eq!(response["result"], json!({}));

    shared.send_log(LogLevel::Info, "tterm", "filtered");
    assert!(receiver.try_recv().is_err(), "info must be filtered");
    shared.send_log(LogLevel::Warning, "tterm", "visible");
    let notification = receiver.recv().await.expect("log notification");
    assert_eq!(notification["method"], "notifications/message");
    assert_eq!(notification["params"]["level"], "warning");
    assert_eq!(notification["params"]["logger"], "tterm");
    assert_eq!(notification["params"]["data"], "visible");
}

#[tokio::test]
async fn resources_subscribe_checks_approval_and_notifies_until_unsubscribed() {
    let fake = basic_fake();
    fake.set_sessions(vec![SessionSummary {
        id: "tab-1".to_string(),
        title: "shell".to_string(),
        kind: "ssh".to_string(),
        host_id: Some("host-1".to_string()),
        ..SessionSummary::default()
    }]);
    let screen = |text: &str| SessionText {
        session_id: "tab-1".to_string(),
        mode: ReadSessionMode::Screen,
        fell_back_to_screen: false,
        text: text.to_string(),
    };
    fake.set_session_text(screen("line-1"));
    fake.set_authorization(Authorization::Deny(
        "The user denied this session read.".to_string(),
    ));
    let mut conn = TestConnection::start(fake.clone(), McpLimits::default()).await;
    initialize_legacy(&mut conn).await;
    let uri = "tterm://sessions/tab-1/screen";
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "resources/subscribe",
        "params": { "uri": uri }
    }))
    .await;
    let denied = conn.recv().await;
    assert_eq!(denied["id"], 2);
    assert_eq!(denied["error"]["code"], -32000);
    fake.set_session_text(screen("line-2"));
    assert!(
        conn.try_recv(Duration::from_millis(700)).await.is_none(),
        "a denied subscribe must not poll"
    );

    fake.set_session_text(screen("line-1"));
    fake.set_authorization(Authorization::Allow { approved: true });
    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "resources/subscribe",
        "params": { "uri": uri }
    }))
    .await;
    let subscribed = conn.recv().await;
    assert_eq!(subscribed["id"], 3);
    assert_eq!(subscribed["result"], json!({}));
    fake.set_session_text(screen("line-3"));
    let updated = conn.recv().await;
    assert_eq!(updated["method"], "notifications/resources/updated");
    assert_eq!(updated["params"]["uri"], uri);

    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "resources/unsubscribe",
        "params": { "uri": uri }
    }))
    .await;
    let unsubscribed = conn.recv().await;
    assert_eq!(unsubscribed["id"], 4);
    assert_eq!(unsubscribed["result"], json!({}));
    fake.set_session_text(screen("line-4"));
    assert!(
        conn.try_recv(Duration::from_millis(700)).await.is_none(),
        "unsubscribed sessions must not notify"
    );

    conn.send(json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "resources/subscribe",
        "params": { "uri": "tterm://hosts" }
    }))
    .await;
    let unsupported = conn.recv().await;
    assert_eq!(unsupported["id"], 5);
    assert_eq!(unsupported["error"]["code"], -32602);
    conn.finish().await.expect("server finishes cleanly");
}

#[tokio::test]
async fn broken_writer_stops_a_subscription_even_with_input_open() {
    use tokio::io::{AsyncWriteExt, BufReader};
    let (mut input, reader) = tokio::io::duplex(1024);
    let (writer, output) = tokio::io::duplex(1024);
    drop(output);
    let request = json!({"jsonrpc":"2.0","id":"watch","method":"subscriptions/listen",
        "params":{"_meta":modern_meta(),"notifications":{"toolsListChanged":true}}});
    input
        .write_all(format!("{request}\n").as_bytes())
        .await
        .unwrap();
    let served = super::serve_connection(
        BufReader::new(reader),
        writer,
        Arc::new(basic_fake()),
        McpLimits::default(),
    );
    let error = tokio::time::timeout(Duration::from_secs(2), served)
        .await
        .unwrap()
        .unwrap_err();
    assert!(error.contains("Failed to write MCP output"), "{error}");
}
