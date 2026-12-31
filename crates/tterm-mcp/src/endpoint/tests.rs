//! Endpoint discovery, hello handling and connection limits.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::{ClientNarrowing, McpAccessLevel};
use tterm_platform::native::local_endpoint;

use super::EndpointNames;
use super::discovery::{self, Discovery, PROTOCOL_VERSION, Transport};
use super::stream::{self, TokioEndpointStream};
use crate::backend::McpBackend;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::{test_host, wait_until};
use crate::protocol::MAX_LINE_BYTES;
use crate::server::connection::{ReadLineOutcome, read_line_limited};
use crate::test_support::{call_request, initialize_request, modern_meta};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn test_dir(label: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let name = format!("tterm-mcp-{label}-{}-{n}", std::process::id());
    #[cfg(unix)]
    let dir = PathBuf::from("/tmp").join(name);
    #[cfg(not(unix))]
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the test folder must be writable");
    dir
}

fn identifier(label: &str) -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    format!("tterm-ep-{label}-{}-{n}", std::process::id())
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

struct TestClient {
    reader: BufReader<ReadHalf<TokioEndpointStream>>,
    writer: WriteHalf<TokioEndpointStream>,
    token: String,
}

impl TestClient {
    async fn connect(ipc_dir: &Path, identifier: &str) -> Self {
        let names = EndpointNames::for_identifier(identifier);
        let connection = local_endpoint::connect(ipc_dir, &names.name, &names.files)
            .expect("the endpoint must accept a local connection");
        let token = connection.token().to_string();
        let stream = stream::into_tokio_stream(connection.into_stream())
            .expect("the test client stream must convert");
        let (read_half, writer) = tokio::io::split(stream);
        Self {
            reader: BufReader::new(read_half),
            writer,
            token,
        }
    }

    async fn send_value(&mut self, value: &Value) {
        let line = serde_json::to_vec(value).expect("value must serialize");
        self.send_bytes(&line).await;
    }

    async fn send_bytes(&mut self, line: &[u8]) {
        self.writer
            .write_all(line)
            .await
            .expect("write must succeed");
        self.writer.write_all(b"\n").await.expect("write newline");
        self.writer.flush().await.expect("flush must succeed");
    }

    async fn try_send_bytes(&mut self, line: &[u8]) -> Result<(), String> {
        self.writer
            .write_all(line)
            .await
            .map_err(|error| error.to_string())?;
        self.writer
            .write_all(b"\n")
            .await
            .map_err(|error| error.to_string())?;
        self.writer.flush().await.map_err(|error| error.to_string())
    }

    async fn recv(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(2), self.recv_line())
            .await
            .expect("timed out waiting for an endpoint response")
            .expect("the endpoint closed the connection");
        serde_json::from_str(&line).expect("the endpoint response must be JSON")
    }

    async fn recv_line(&mut self) -> Result<String, String> {
        match read_line_limited(&mut self.reader, MAX_LINE_BYTES).await? {
            ReadLineOutcome::Line(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            ReadLineOutcome::Oversized => Err("oversized line".to_string()),
            ReadLineOutcome::Eof => Err("eof".to_string()),
        }
    }

    async fn expect_closed(&mut self, wait: Duration) -> bool {
        matches!(
            tokio::time::timeout(wait, self.recv_line()).await,
            Ok(Err(_))
        )
    }
}

fn hello_for(token: &str) -> Value {
    let mut hello = json!({
        "tterm_bridge": 1,
        "bridge_pid": 12345,
        "parent": { "pid": 12000, "name": "claude" },
        "context": { "tab_id": "tab-1", "session_nonce": 3 },
        "narrowing": { "max_access": "readOnly", "groups": ["prod/web"] }
    });
    if !token.is_empty() {
        hello["token"] = Value::String(token.to_string());
    }
    hello
}

fn start_server(
    identifier: &str,
    dir: &Path,
    fake: &FakeBackend,
    limits: McpLimits,
) -> super::EndpointServer {
    let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
    super::start(identifier, dir, backend, limits).expect("the endpoint must start")
}

fn basic_fake() -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake
}

#[test]
fn discovery_file_round_trips_with_owner_only_permissions() {
    let dir = test_dir("discovery");
    let identifier = identifier("discovery");
    let discovery = Discovery {
        protocol_version: PROTOCOL_VERSION,
        identifier: identifier.clone(),
        #[cfg(unix)]
        transport: Transport::Unix,
        #[cfg(not(unix))]
        transport: Transport::Loopback,
        #[cfg(unix)]
        endpoint: "/tmp/tterm-discovery.sock".to_string(),
        #[cfg(not(unix))]
        endpoint: "127.0.0.1:43210".to_string(),
        #[cfg(windows)]
        token_path: Some("/tmp/tterm-discovery.token".to_string()),
        #[cfg(not(windows))]
        token_path: None,
    };
    let path = discovery::path(&dir, &identifier);
    discovery::write(&path, &discovery).expect("the discovery file must be written");
    let read = discovery::read(&path).expect("the discovery file must read back");
    assert_eq!(read, discovery);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)
            .expect("the discovery file exists")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    cleanup(&dir);
}

#[tokio::test]
async fn valid_hello_serves_initialize_list_and_call_with_connection_info() {
    let dir = test_dir("hello");
    let identifier = identifier("hello");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    assert!(server.discovery_path().exists());
    let discovery_path = server.discovery_path().to_path_buf();
    let endpoint_path = server.endpoint_path().to_path_buf();
    let stored = discovery::read(&discovery_path).expect("the endpoint publishes discovery");
    assert_eq!(stored.identifier, identifier);
    let mut client = TestClient::connect(&dir, &identifier).await;

    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    let init = client.recv().await;
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    client
        .send_value(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .await;
    let list = client.recv().await;
    assert_eq!(list["id"], 2);
    assert!(
        list["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_hosts"))
    );

    client
        .send_value(&call_request(3, "list_hosts", json!({}), None))
        .await;
    let call = client.recv().await;
    assert_eq!(call["id"], 3);
    assert_eq!(
        call["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    let calls = fake.authorize_calls();
    let info = &calls.first().expect("authorization was called").connection;
    assert_eq!(
        info.narrowing,
        Some(ClientNarrowing {
            max_access: Some(McpAccessLevel::ReadOnly),
            groups: vec!["prod/web".to_string()],
        })
    );
    assert_eq!(
        info.tab_context
            .as_ref()
            .map(|context| context.tab_id.as_str()),
        Some("tab-1")
    );
    assert_eq!(
        info.tab_context
            .as_ref()
            .and_then(|context| context.session_nonce),
        Some(3)
    );
    assert_eq!(info.parent_pid, Some(12000));
    assert_eq!(info.parent_name.as_deref(), Some("claude"));

    drop(server);
    assert!(!discovery_path.exists(), "discovery must be removed");
    assert!(!endpoint_path.exists(), "endpoint file must be removed");
    #[cfg(windows)]
    if let Some(token_path) = stored.token_path {
        assert!(
            !Path::new(&token_path).exists(),
            "token file must be removed"
        );
    }
    cleanup(&dir);
}

#[cfg(unix)]
#[tokio::test]
async fn unix_endpoint_serves_a_local_connection() {
    let dir = test_dir("unix");
    let identifier = identifier("unix");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    let ping = client.recv().await;
    assert_eq!(ping["id"], 1);
    assert_eq!(ping["result"], json!({}));
    drop(server);
    cleanup(&dir);
}

#[cfg(windows)]
#[tokio::test]
async fn windows_wrong_token_is_refused() {
    let dir = test_dir("token");
    let identifier = identifier("token");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut bad = TestClient::connect(&dir, &identifier).await;
    let mut hello = hello_for(&bad.token);
    hello["token"] = Value::String("0".repeat(64));
    bad.send_value(&hello).await;
    bad.send_value(&initialize_request(1, "2025-06-18")).await;
    assert!(
        bad.expect_closed(Duration::from_secs(2)).await,
        "a wrong token must drop the connection"
    );

    let mut good = TestClient::connect(&dir, &identifier).await;
    good.send_value(&hello_for(&good.token)).await;
    good.send_value(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    let ping = good.recv().await;
    assert_eq!(ping["id"], 2);
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn extra_connection_beyond_max_clients_is_refused() {
    let dir = test_dir("limit");
    let identifier = identifier("limit");
    let fake = basic_fake();
    let limits = McpLimits {
        max_clients: 1,
        ..McpLimits::default()
    };
    let server = start_server(&identifier, &dir, &fake, limits);
    let mut first = TestClient::connect(&dir, &identifier).await;
    first.send_value(&hello_for(&first.token)).await;
    first
        .send_value(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(first.recv().await["id"], 1);

    let mut second = TestClient::connect(&dir, &identifier).await;
    let hello = serde_json::to_vec(&hello_for(&second.token)).expect("hello serializes");
    let _ = second.try_send_bytes(&hello).await;
    assert!(
        second.expect_closed(Duration::from_secs(2)).await,
        "a connection beyond the cap must be dropped"
    );

    first
        .send_value(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    assert_eq!(first.recv().await["id"], 2);
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn connected_client_is_registered_updated_counted_and_removed() {
    let dir = test_dir("registry");
    let identifier = identifier("registry");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    assert!(server.is_listening());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the client did not appear after hello"
    );
    let registered = server.clients().remove(0);
    assert_eq!(registered.parent_name.as_deref(), Some("claude"));
    assert_eq!(registered.parent_pid, Some(12000));
    assert_eq!(registered.client_name, None);
    assert_eq!(registered.client_version, None);
    assert!(registered.connected_at > 0, "connection time must be set");
    assert_eq!(registered.call_count, 0);
    let connection_id = registered.connection_id;

    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    let init = client.recv().await;
    assert_eq!(init["id"], 1);
    assert!(
        wait_until(
            || server.clients().first().is_some_and(|client| {
                client.client_name.as_deref() == Some("test-client")
                    && client.client_version.as_deref() == Some("1.0")
            }),
            Duration::from_secs(2)
        )
        .await,
        "the handshake did not update the client identity"
    );

    client
        .send_value(&call_request(2, "list_hosts", json!({}), None))
        .await;
    assert_eq!(client.recv().await["id"], 2);
    client
        .send_value(&call_request(3, "list_hosts", json!({}), None))
        .await;
    assert_eq!(client.recv().await["id"], 3);
    assert!(
        wait_until(
            || server
                .clients()
                .first()
                .is_some_and(|client| client.call_count == 2),
            Duration::from_secs(2)
        )
        .await,
        "the call count did not increase for tools/call"
    );

    drop(client);
    assert!(
        wait_until(|| server.clients().is_empty(), Duration::from_secs(2)).await,
        "the client did not disappear after closing"
    );
    assert!(
        wait_until(
            || fake
                .closed_connections()
                .iter()
                .any(|closed| closed == &connection_id),
            Duration::from_secs(2)
        )
        .await,
        "the backend was not told the connection closed"
    );
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn modern_request_updates_client_identity_in_registry() {
    let dir = test_dir("modern-registry");
    let identifier = identifier("modern-registry");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the client did not appear after hello"
    );
    client
        .send_value(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": modern_meta() }
        }))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    assert!(
        wait_until(
            || server.clients().first().is_some_and(|client| {
                client.client_name.as_deref() == Some("test-client")
                    && client.client_version.as_deref() == Some("1.0")
            }),
            Duration::from_secs(2)
        )
        .await,
        "the modern handshake did not update the client identity"
    );
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn disconnect_client_closes_only_that_connection_and_keeps_listening() {
    let dir = test_dir("disconnect");
    let identifier = identifier("disconnect");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut first = TestClient::connect(&dir, &identifier).await;
    first.send_value(&hello_for(&first.token)).await;
    first
        .send_value(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(first.recv().await["id"], 1);
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the first client did not register"
    );
    let first_id = server.clients()[0].connection_id.clone();

    let mut second = TestClient::connect(&dir, &identifier).await;
    second.send_value(&hello_for(&second.token)).await;
    second
        .send_value(&json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }))
        .await;
    assert_eq!(second.recv().await["id"], 2);
    assert!(
        wait_until(|| server.clients().len() == 2, Duration::from_secs(2)).await,
        "the second client did not register"
    );

    assert!(server.disconnect_client(&first_id));
    assert!(
        first.expect_closed(Duration::from_secs(2)).await,
        "the disconnected client did not close"
    );
    assert!(
        wait_until(
            || server
                .clients()
                .iter()
                .all(|client| client.connection_id != first_id),
            Duration::from_secs(2)
        )
        .await,
        "the disconnected client stayed in the registry"
    );
    assert!(
        wait_until(
            || fake
                .closed_connections()
                .iter()
                .any(|closed| closed == &first_id),
            Duration::from_secs(2)
        )
        .await,
        "the backend was not told the disconnected client closed"
    );

    second
        .send_value(&json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }))
        .await;
    assert_eq!(second.recv().await["id"], 3);

    let mut third = TestClient::connect(&dir, &identifier).await;
    third.send_value(&hello_for(&third.token)).await;
    third
        .send_value(&json!({ "jsonrpc": "2.0", "id": 4, "method": "ping" }))
        .await;
    assert_eq!(third.recv().await["id"], 4);
    assert!(
        wait_until(|| server.clients().len() == 2, Duration::from_secs(2)).await,
        "the listener did not accept a new client after disconnect"
    );
    assert!(server.is_listening());
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn disconnect_client_cancels_in_flight_call() {
    let dir = test_dir("disconnect-cancel");
    let identifier = identifier("disconnect-cancel");
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    client
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    assert!(
        wait_until(|| fake.started_run_commands() == 1, Duration::from_secs(2)).await,
        "the held command never started"
    );
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the client did not register"
    );
    let connection_id = server.clients()[0].connection_id.clone();
    assert!(server.disconnect_client(&connection_id));
    assert!(
        wait_until(
            || fake.cancelled_run_commands() == 1,
            Duration::from_secs(2)
        )
        .await,
        "the in-flight call was not cancelled when its client disconnected"
    );
    assert!(client.expect_closed(Duration::from_secs(2)).await);
    assert!(server.is_listening());
    drop(server);
    cleanup(&dir);
}

#[test]
fn stop_is_idempotent_and_reports_not_listening() {
    let dir = test_dir("stop");
    let identifier = identifier("stop");
    let fake = basic_fake();
    let mut server = start_server(&identifier, &dir, &fake, McpLimits::default());
    assert!(server.is_listening());
    server.stop();
    assert!(!server.is_listening());
    server.stop();
    assert!(!server.is_listening());
    cleanup(&dir);
}

#[tokio::test]
async fn activity_snapshot_lists_a_client_and_call_until_the_call_finishes() {
    let dir = test_dir("snapshot");
    let identifier = identifier("snapshot");
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    client
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    assert!(
        wait_until(
            || {
                fake.started_run_commands() == 1
                    && server.activity_snapshot(true).active_calls.len() == 1
            },
            Duration::from_secs(2)
        )
        .await,
        "the active call did not appear in the snapshot"
    );

    let snapshot = server.activity_snapshot(true);
    assert!(snapshot.enabled);
    assert!(snapshot.listening);
    assert_eq!(snapshot.clients.len(), 1);
    let connected = &snapshot.clients[0];
    assert_eq!(connected.client_name.as_deref(), Some("test-client"));
    assert_eq!(connected.client_version.as_deref(), Some("1.0"));
    assert_eq!(connected.parent_name.as_deref(), Some("claude"));
    assert!(connected.connected_at > 0);
    assert_eq!(connected.call_count, 1);
    let call = &snapshot.active_calls[0];
    assert_eq!(call.connection_id, connected.connection_id);
    assert_eq!(call.client_name.as_deref(), Some("test-client"));
    assert_eq!(call.tool_name, "run_command");

    fake.release_run_commands();
    assert_eq!(client.recv().await["id"], 2);
    assert!(
        wait_until(
            || server.activity_snapshot(true).active_calls.is_empty(),
            Duration::from_secs(2)
        )
        .await,
        "the finished call stayed in the snapshot"
    );
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn activity_snapshot_never_contains_tool_argument_text() {
    let dir = test_dir("snapshot-args");
    let identifier = identifier("snapshot-args");
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    let marker = "snapshot-secret-command-9f3a";
    client
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": marker, "stdin": "secret-stdin" }),
            None,
        ))
        .await;
    assert!(
        wait_until(
            || {
                fake.started_run_commands() == 1
                    && server.activity_snapshot(true).active_calls.len() == 1
            },
            Duration::from_secs(2)
        )
        .await,
        "the active call did not appear in the snapshot"
    );
    let snapshot = server.activity_snapshot(true);
    let rendered = format!("{snapshot:?}");
    assert!(!rendered.contains(marker), "{rendered}");
    assert!(!rendered.contains("secret-stdin"), "{rendered}");
    fake.release_run_commands();
    assert_eq!(client.recv().await["id"], 2);
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn disconnecting_one_client_cancels_only_that_clients_call() {
    let dir = test_dir("disconnect-two");
    let identifier = identifier("disconnect-two");
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut first = TestClient::connect(&dir, &identifier).await;
    first.send_value(&hello_for(&first.token)).await;
    first.send_value(&initialize_request(1, "2025-06-18")).await;
    assert_eq!(first.recv().await["id"], 1);
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the first client did not register"
    );
    let first_id = server.clients()[0].connection_id.clone();

    let mut second = TestClient::connect(&dir, &identifier).await;
    second.send_value(&hello_for(&second.token)).await;
    second
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    assert_eq!(second.recv().await["id"], 1);
    assert!(
        wait_until(|| server.clients().len() == 2, Duration::from_secs(2)).await,
        "the second client did not register"
    );
    let second_id = server
        .clients()
        .into_iter()
        .find(|client| client.connection_id != first_id)
        .expect("second client id")
        .connection_id;

    first
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    second
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    assert!(
        wait_until(
            || {
                fake.started_run_commands() == 2
                    && server.activity_snapshot(true).active_calls.len() == 2
            },
            Duration::from_secs(2)
        )
        .await,
        "both calls did not start"
    );

    assert!(server.disconnect_client(&first_id));
    assert!(first.expect_closed(Duration::from_secs(2)).await);
    assert!(
        wait_until(
            || {
                fake.cancelled_run_commands() == 1
                    && server
                        .activity_snapshot(true)
                        .active_calls
                        .iter()
                        .all(|call| call.connection_id != first_id)
                    && server
                        .activity_snapshot(true)
                        .active_calls
                        .iter()
                        .any(|call| call.connection_id == second_id)
            },
            Duration::from_secs(2)
        )
        .await,
        "disconnect did not cancel exactly the first client's call"
    );
    assert_eq!(fake.cancelled_run_commands(), 1);
    assert!(server.is_listening());

    fake.release_run_commands();
    assert_eq!(second.recv().await["id"], 2);
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn stopping_the_endpoint_cancels_in_flight_calls_and_disconnects_clients() {
    let dir = test_dir("stop-cancel");
    let identifier = identifier("stop-cancel");
    let fake = basic_fake();
    fake.set_hold_run_command(true);
    let mut server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&initialize_request(1, "2025-06-18"))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    client
        .send_value(&call_request(
            2,
            "run_command",
            json!({ "host": "prod-web-1", "command": "sleep 60" }),
            None,
        ))
        .await;
    assert!(
        wait_until(
            || {
                fake.started_run_commands() == 1
                    && server.activity_snapshot(true).active_calls.len() == 1
            },
            Duration::from_secs(2)
        )
        .await,
        "the call did not start"
    );
    server.stop();
    assert!(!server.is_listening());
    assert_eq!(fake.cancelled_run_commands(), 1);
    assert!(server.clients().is_empty());
    assert!(server.activity_snapshot(true).active_calls.is_empty());
    // Stop broadcasts a final shutdown log notification before closing.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, client.recv_line()).await {
            Ok(Ok(line)) => {
                let message: Value = serde_json::from_str(&line).expect("valid notification JSON");
                assert_eq!(message["method"], "notifications/message");
            }
            Ok(Err(_)) => break,
            Err(_) => panic!("client connection did not close after endpoint stop"),
        }
    }
    cleanup(&dir);
}

#[tokio::test]
async fn notify_tools_changed_requires_a_legacy_handshake() {
    let dir = test_dir("notify-tools");
    let identifier = identifier("notify-tools");
    let fake = basic_fake();
    let server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the client did not register"
    );
    server.notify_tools_changed();
    client
        .send_value(&initialize_request(2, "2025-06-18"))
        .await;
    assert_eq!(
        client.recv().await["id"],
        2,
        "no notification before initialize"
    );
    server.notify_tools_changed();
    let notification = client.recv().await;
    assert_eq!(notification["jsonrpc"], "2.0");
    assert_eq!(notification["method"], "notifications/tools/list_changed");
    assert_eq!(notification["params"], json!({}));
    drop(server);
    cleanup(&dir);
}

#[tokio::test]
async fn stop_broadcasts_shutdown_log_before_closing_clients() {
    let dir = test_dir("stop-log");
    let identifier = identifier("stop-log");
    let fake = basic_fake();
    let mut server = start_server(&identifier, &dir, &fake, McpLimits::default());
    let mut client = TestClient::connect(&dir, &identifier).await;
    client.send_value(&hello_for(&client.token)).await;
    client
        .send_value(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(client.recv().await["id"], 1);
    assert!(
        wait_until(|| server.clients().len() == 1, Duration::from_secs(2)).await,
        "the client did not register"
    );
    server.stop();
    let log = client.recv().await;
    assert_eq!(log["method"], "notifications/message");
    assert_eq!(log["params"]["level"], "warning");
    assert!(
        log["params"]["data"]
            .as_str()
            .is_some_and(|text| text.contains("shutting down")),
        "unexpected shutdown log: {log}"
    );
    assert!(client.expect_closed(Duration::from_secs(2)).await);
    cleanup(&dir);
}
