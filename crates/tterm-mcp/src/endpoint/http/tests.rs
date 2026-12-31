//! End-to-end tests for the loopback Streamable HTTP MCP endpoint.

mod lan_https;
mod modern;

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::McpAccessLevel;

use super::{HttpEndpointConfig, HttpEndpointMode, HttpEndpointServer};
use crate::backend::McpBackend;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
use crate::endpoint::activity::McpActivity;
use crate::test_support::{call_request, initialize_request, modern_meta};

pub(super) const TOKEN: &str = "test-remote-token";

pub(super) struct TestResponse {
    pub(super) status: u16,
    pub(super) headers: HashMap<String, String>,
    pub(super) body: Vec<u8>,
}

impl TestResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub(super) fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("response body must be JSON")
    }
}

struct TestServer {
    server: HttpEndpointServer,
    fake: FakeBackend,
    addr: SocketAddr,
}

impl TestServer {
    fn start() -> Self {
        Self::with_backend(FakeBackend::new(), McpLimits::default())
    }

    fn with_backend(fake: FakeBackend, limits: McpLimits) -> Self {
        fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
        let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
        let activity = Arc::new(McpActivity::new());
        let server = HttpEndpointServer::start(
            HttpEndpointConfig {
                mode: HttpEndpointMode::LoopbackHttp { port: 0 },
                bearer_token: TOKEN.to_string(),
                limits,
            },
            backend,
            activity,
        )
        .expect("the HTTP endpoint must start");
        let addr = server.listen_addr();
        Self { server, fake, addr }
    }

    fn post_json(&self, message: &Value, headers: &[(&str, &str)]) -> TestResponse {
        let body = serde_json::to_vec(message).expect("message must serialize");
        self.send(&build_request(
            "POST",
            "/mcp",
            self.addr,
            Some(TOKEN),
            headers,
            &body,
        ))
    }

    fn send(&self, raw: &[u8]) -> TestResponse {
        send_raw(self.addr, raw)
    }
}

pub(super) fn build_request(
    method: &str,
    path: &str,
    addr: SocketAddr,
    token: Option<&str>,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Vec<u8> {
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        head.push_str(&format!("Host: 127.0.0.1:{}\r\n", addr.port()));
    }
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Ok(message) = serde_json::from_slice::<Value>(body)
        && message["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].is_string()
        && !headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("mcp-method"))
    {
        let method = message["method"].as_str().unwrap();
        head.push_str(&format!("Mcp-Method: {method}\r\nMCP-Protocol-Version: 2026-07-28\r\nAccept: application/json, text/event-stream\r\n"));
        let params = &message["params"];
        if let Some(name) = params
            .get("name")
            .or_else(|| params.get("uri"))
            .and_then(Value::as_str)
        {
            head.push_str(&format!("Mcp-Name: {name}\r\n"));
        }
    }
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    let mut raw = head.into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn send_raw(addr: SocketAddr, raw: &[u8]) -> TestResponse {
    let mut stream = TcpStream::connect(addr).expect("connect to the HTTP endpoint");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("set write timeout");
    stream.write_all(raw).expect("write the request");
    stream.flush().expect("flush the request");
    let mut buffer = Vec::new();
    stream.read_to_end(&mut buffer).expect("read the response");
    parse_response(&buffer)
}

pub(super) fn parse_response(raw: &[u8]) -> TestResponse {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("the response must contain a header terminator");
    let head = std::str::from_utf8(&raw[..split]).expect("the response head must be UTF-8");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("a status line");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .expect("a numeric status code");
    let mut headers = HashMap::new();
    for line in lines {
        let (name, value) = line.split_once(':').expect("a response header");
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    TestResponse {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

pub(super) fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    condition()
}

#[test]
fn missing_or_wrong_bearer_token_returns_401() {
    let test = TestServer::start();
    let body = b"{}";
    let headers = [("Host", format!("127.0.0.1:{}", test.addr.port()))];
    let header_refs: Vec<(&str, &str)> = headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let missing = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        None,
        &header_refs,
        body,
    ));
    assert_eq!(missing.status, 401);
    assert_eq!(missing.header("www-authenticate"), Some("Bearer"));
    assert_eq!(missing.header("cache-control"), Some("no-store"));
    assert_eq!(missing.header("connection"), Some("close"));

    let wrong = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some("wrong-token"),
        &[],
        body,
    ));
    assert_eq!(wrong.status, 401);
    assert_eq!(wrong.header("www-authenticate"), Some("Bearer"));
}

#[test]
fn invalid_host_or_origin_returns_403() {
    let test = TestServer::start();
    let body = b"{}";
    let bad_host = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Host", "evil.example:3847")],
        body,
    ));
    assert_eq!(bad_host.status, 403);

    let bad_origin = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Origin", "http://evil.example")],
        body,
    ));
    assert_eq!(bad_origin.status, 403);

    let localhost = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Host", &format!("localhost:{}", test.addr.port()))],
        body,
    ));
    assert_ne!(localhost.status, 403, "localhost must be accepted");
}

#[test]
fn wrong_method_and_path_are_rejected() {
    let test = TestServer::start();
    let get = test.send(&build_request(
        "GET",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[],
        b"",
    ));
    assert_eq!(get.status, 405);
    assert_eq!(get.header("allow"), Some("POST"));

    let unknown = test.send(&build_request(
        "POST",
        "/unknown",
        test.addr,
        Some(TOKEN),
        &[],
        b"{}",
    ));
    assert_eq!(unknown.status, 404);
}

#[test]
fn oversized_body_returns_413() {
    let test = TestServer::start();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n\r\n",
        test.addr.port(),
        crate::protocol::MAX_LINE_BYTES + 1
    );
    let declared = test.send(head.as_bytes());
    assert_eq!(declared.status, 413);

    let chunked = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
        test.addr.port(),
        crate::protocol::MAX_LINE_BYTES + 1
    );
    let oversized_chunk = test.send(chunked.as_bytes());
    assert_eq!(oversized_chunk.status, 413);
}

#[test]
fn modern_flow_marks_connection_remote_and_returns_modern_metadata() {
    let test = TestServer::start();

    let discover = test.post_json(
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": modern_meta() }
        }),
        &[],
    );
    assert_eq!(discover.status, 200, "{:?}", discover.body);
    let discover_json = discover.json();
    assert_eq!(discover_json["result"]["ttlMs"], 0);
    assert_eq!(discover_json["result"]["cacheScope"], "private");
    assert_eq!(discover_json["result"]["resultType"], "complete");
    assert_eq!(discover.header("cache-control"), Some("no-store"));
    assert_eq!(discover.header("connection"), Some("close"));
    assert_eq!(
        discover
            .header("content-length")
            .and_then(|value| value.parse::<usize>().ok()),
        Some(discover.body.len())
    );

    let list = test.post_json(
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "_meta": modern_meta() }
        }),
        &[],
    );
    assert_eq!(list.status, 200, "{:?}", list.body);
    let list_json = list.json();
    assert_eq!(list_json["result"]["ttlMs"], 0);
    assert_eq!(list_json["result"]["cacheScope"], "private");
    assert!(
        list_json["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_hosts"))
    );

    let call = test.post_json(
        &call_request(3, "list_hosts", json!({}), Some(modern_meta())),
        &[],
    );
    assert_eq!(call.status, 200, "{:?}", call.body);
    let call_json = call.json();
    assert_eq!(call_json["id"], 3);
    assert_eq!(
        call_json["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    let calls = test.fake.authorize_calls();
    let connection = &calls.first().expect("authorization was called").connection;
    assert!(connection.is_remote);
    assert!(
        connection
            .remote_addr
            .as_deref()
            .is_some_and(|address| !address.is_empty())
    );
}

#[test]
fn legacy_flow_uses_a_session_header_and_cleans_up_on_delete() {
    let test = TestServer::start();
    let initialize = test.post_json(&initialize_request(1, "2025-11-25"), &[]);
    assert_eq!(initialize.status, 200, "{:?}", initialize.body);
    let initialize_json = initialize.json();
    assert_eq!(initialize_json["result"]["protocolVersion"], "2025-11-25");
    let session_id = initialize
        .header("mcp-session-id")
        .expect("initialize must return a session id")
        .to_string();
    assert!(!session_id.is_empty());
    assert_eq!(initialize.header("cache-control"), Some("no-store"));

    let clients = test.server.clients();
    assert_eq!(clients.len(), 1);
    assert!(clients[0].is_remote);
    assert!(
        clients[0]
            .remote_addr
            .as_deref()
            .is_some_and(|address| !address.is_empty())
    );

    let session_header = [("Mcp-Session-Id", session_id.as_str())];
    let initialized = test.post_json(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        &session_header,
    );
    assert_eq!(initialized.status, 202);

    let list = test.post_json(
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        &session_header,
    );
    assert_eq!(list.status, 200, "{:?}", list.body);
    assert!(
        list.json()["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_hosts"))
    );

    let call = test.post_json(
        &call_request(3, "list_hosts", json!({}), None),
        &session_header,
    );
    assert_eq!(call.status, 200, "{:?}", call.body);
    assert_eq!(
        call.json()["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    let calls = test.fake.authorize_calls();
    let connection = &calls.first().expect("authorization was called").connection;
    assert!(connection.is_remote);

    let delete = test.send(&build_request(
        "DELETE",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &session_header,
        b"",
    ));
    assert_eq!(delete.status, 204);
    assert!(test.server.clients().is_empty());
    let after_delete = test.post_json(
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }),
        &session_header,
    );
    assert_eq!(after_delete.status, 404);
}

#[test]
fn chunked_request_body_is_parsed_and_answered() {
    let test = TestServer::start();
    let message = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": { "_meta": modern_meta() }
    });
    let body = serde_json::to_vec(&message).expect("message must serialize");
    let split = body.len() / 2;
    let mut raw = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nMCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/list\r\nTransfer-Encoding: chunked\r\n\r\n",
        test.addr.port()
    )
    .into_bytes();
    raw.extend_from_slice(format!("{:x}\r\n", split).as_bytes());
    raw.extend_from_slice(&body[..split]);
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(format!("{:x}\r\n", body.len() - split).as_bytes());
    raw.extend_from_slice(&body[split..]);
    raw.extend_from_slice(b"\r\n0\r\n\r\n");
    let response = test.send(&raw);
    assert_eq!(response.status, 200, "{:?}", response.body);
    let value = response.json();
    assert_eq!(value["id"], 1);
    assert!(value["result"]["tools"].as_array().is_some());
}

#[test]
fn invalid_json_returns_parse_error_body() {
    let test = TestServer::start();
    let response = test.send(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[],
        b"{not json",
    ));
    assert_eq!(response.status, 400);
    let value = response.json();
    assert_eq!(value["error"]["code"], -32700);

    let batch = test.post_json(&json!([]), &[]);
    assert_eq!(batch.status, 400);
    assert_eq!(batch.json()["error"]["code"], -32600);
}

#[test]
fn disconnecting_a_remote_client_cancels_its_in_flight_call() {
    let test = TestServer::start();
    test.fake.set_hold_run_command(true);
    let initialize = test.post_json(&initialize_request(1, "2025-11-25"), &[]);
    let session_id = initialize
        .header("mcp-session-id")
        .expect("initialize must return a session id")
        .to_string();
    let connection_id = test.server.clients()[0].connection_id.clone();
    let addr = test.addr;
    let call = call_request(
        2,
        "run_command",
        json!({ "host": "prod-web-1", "command": "sleep 60" }),
        None,
    );
    let handle = thread::spawn(move || {
        let body = serde_json::to_vec(&call).expect("call must serialize");
        send_raw(
            addr,
            &build_request(
                "POST",
                "/mcp",
                addr,
                Some(TOKEN),
                &[("Mcp-Session-Id", session_id.as_str())],
                &body,
            ),
        )
    });
    assert!(
        wait_until(
            || test.fake.started_run_commands() == 1,
            Duration::from_secs(2)
        ),
        "the held command did not start"
    );
    assert!(test.server.disconnect_client(&connection_id));
    assert!(
        wait_until(
            || test.fake.cancelled_run_commands() == 1,
            Duration::from_secs(2)
        ),
        "disconnect did not cancel the in-flight call"
    );
    let response = handle.join().expect("the request thread must finish");
    assert_eq!(response.status, 202);
    assert!(test.server.clients().is_empty());
}

#[test]
fn stop_releases_the_loopback_port() {
    let mut test = TestServer::start();
    assert_eq!(test.server.listen_addr(), test.addr);
    assert_eq!(
        test.server.url(),
        format!("http://127.0.0.1:{}/mcp", test.addr.port())
    );
    let connection = TcpStream::connect(test.addr).expect("the server is listening");
    drop(connection);
    test.server.stop();
    assert!(
        TcpStream::connect_timeout(&test.addr, Duration::from_millis(200)).is_err(),
        "the port must refuse connections after stop"
    );
}

#[test]
fn remote_stop_only_cancels_its_own_calls() {
    let mut test = TestServer::start();
    let init = test
        .post_json(&initialize_request(1, "2025-11-25"), &[])
        .json();
    assert_eq!(
        init["result"]["capabilities"]["resources"]["subscribe"],
        false
    );
    let remote_id = test.server.clients()[0].connection_id.clone();
    let activity = Arc::clone(&test.server.state.activity);
    let local = crate::backend::CancelToken::new();
    let remote = crate::backend::CancelToken::new();
    activity.call_started("local", None, "run_command", local.clone());
    activity.call_started(&remote_id, None, "run_command", remote.clone());
    test.server.stop();
    assert!(remote.is_cancelled());
    assert!(!local.is_cancelled());
    let snapshot = activity.snapshot(true, true, vec![]);
    assert_eq!(snapshot.active_calls.len(), 1);
    assert_eq!(snapshot.active_calls[0].connection_id, "local");
}

#[test]
fn rejected_initialize_does_not_consume_a_session() {
    let server = TestServer::with_backend(
        FakeBackend::new(),
        McpLimits {
            max_clients: 1,
            ..Default::default()
        },
    );
    let mut request = initialize_request(1, "2025-11-25");
    request["params"]["protocolVersion"] = json!(123);
    let rejected = server.post_json(&request, &[]);
    assert_eq!(rejected.json()["error"]["code"], -32602);
    assert!(rejected.header("mcp-session-id").is_none());
    assert!(server.server.clients().is_empty());
    let next = server.post_json(&initialize_request(2, "2025-11-25"), &[]);
    assert!(next.header("mcp-session-id").is_some());
}

#[tokio::test(start_paused = true)]
async fn slow_reader_cannot_hold_a_response_slot_indefinitely() {
    let (mut writer, _reader) = tokio::io::duplex(1);
    let response = super::response::HttpResponse::new(200);
    let err = super::response::write_response(&mut writer, response)
        .await
        .unwrap_err();
    assert!(err.contains("timed out"), "{err}");
}
