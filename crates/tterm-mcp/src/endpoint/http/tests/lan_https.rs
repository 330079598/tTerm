//! End-to-end tests for the direct LAN HTTPS MCP endpoint.

use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::cidr::parse_cidr;
use tterm_core::mcp::remote_tls::{
    build_rustls_server_config_in, ca_cert_path, generate_local_ca_and_server_cert_in,
};

use super::super::{HttpEndpointConfig, HttpEndpointMode, HttpEndpointServer};
use super::{TOKEN, TestResponse, build_request, parse_response};
use crate::backend::McpBackend;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
use crate::endpoint::activity::McpActivity;
use crate::test_support::{call_request, modern_meta};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

struct TestTempDir {
    path: PathBuf,
}

impl TestTempDir {
    fn new() -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "tterm-mcp-lan-test-{}-{id}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create temporary TLS directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after the epoch")
        .as_secs() as i64
}

fn test_tls_config(config_dir: &Path, bind_ip: IpAddr) -> Arc<rustls::ServerConfig> {
    let material = generate_local_ca_and_server_cert_in(config_dir, bind_ip)
        .unwrap_or_else(|error| panic!("generate local TLS material: {error}"));
    let (config, _) =
        build_rustls_server_config_in(config_dir, Some(&material.fingerprint_sha256), now_unix())
            .unwrap_or_else(|error| panic!("build TLS server config: {error}"));
    config
}

fn client_config_with_roots(roots: rustls::RootCertStore) -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default protocol versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
}

fn client_config_trusting(ca_pem: &str) -> Arc<rustls::ClientConfig> {
    let ca_der = CertificateDer::from_pem_slice(ca_pem.as_bytes()).expect("CA certificate PEM");
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca_der).expect("trust the generated CA");
    client_config_with_roots(roots)
}

fn untrusted_client_config() -> Arc<rustls::ClientConfig> {
    client_config_with_roots(rustls::RootCertStore::empty())
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build TLS client runtime");
    runtime.block_on(future)
}

async fn tls_connect(
    addr: SocketAddr,
    config: Arc<rustls::ClientConfig>,
) -> Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>, String> {
    let stream = tokio::net::TcpStream::connect(addr)
        .await
        .map_err(|error| format!("connect failed: {error}"))?;
    let server_name = ServerName::try_from("127.0.0.1".to_string())
        .map_err(|_| "invalid server name".to_string())?;
    tokio_rustls::TlsConnector::from(config)
        .connect(server_name, stream)
        .await
        .map_err(|error| format!("TLS handshake failed: {error}"))
}

fn response_complete(raw: &[u8]) -> bool {
    let Some(split) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let head = match std::str::from_utf8(&raw[..split]) {
        Ok(head) => head,
        Err(_) => return false,
    };
    let content_length = head.split("\r\n").skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            value.trim().parse::<usize>().ok()
        } else {
            None
        }
    });
    content_length.is_some_and(|length| raw.len() >= split + 4 + length)
}

async fn read_tls_response<S: AsyncRead + Unpin>(stream: &mut S) -> TestResponse {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if response_complete(&buffer) {
                    break;
                }
            }
            Err(error) if error.kind() == ErrorKind::UnexpectedEof && !buffer.is_empty() => break,
            Err(error) => panic!("read TLS response: {error}"),
        }
    }
    parse_response(&buffer)
}

struct LanTestServer {
    server: HttpEndpointServer,
    fake: FakeBackend,
    addr: SocketAddr,
    client_config: Arc<rustls::ClientConfig>,
    _dir: TestTempDir,
}

impl LanTestServer {
    fn start() -> Self {
        Self::start_with_allowed(&["127.0.0.0/8"])
    }

    fn start_with_allowed(allowed: &[&str]) -> Self {
        let dir = TestTempDir::new();
        let bind_ip = IpAddr::from([127, 0, 0, 1]);
        let tls_config = test_tls_config(dir.path(), bind_ip);
        let allowed_cidrs = allowed
            .iter()
            .map(|text| parse_cidr(text).expect("valid test CIDR"))
            .collect();
        let fake = FakeBackend::new();
        fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
        let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
        let activity = Arc::new(McpActivity::new());
        let server = start_server(
            HttpEndpointMode::LanHttps {
                bind_addr: bind_ip,
                port: 0,
                tls_config,
                allowed_cidrs,
            },
            backend,
            activity,
        )
        .unwrap_or_else(|error| panic!("the LAN HTTPS endpoint must start: {error}"));
        let addr = server.listen_addr();
        let ca_pem = std::fs::read_to_string(ca_cert_path(dir.path()))
            .expect("read the generated CA certificate");
        let client_config = client_config_trusting(&ca_pem);
        Self {
            server,
            fake,
            addr,
            client_config,
            _dir: dir,
        }
    }

    fn tls_exchange(&self, raw: &[u8]) -> TestResponse {
        let client_config = Arc::clone(&self.client_config);
        let addr = self.addr;
        block_on(async move {
            let mut stream = tls_connect(addr, client_config)
                .await
                .expect("TLS handshake must succeed");
            stream.write_all(raw).await.expect("write the TLS request");
            stream.flush().await.expect("flush the TLS request");
            read_tls_response(&mut stream).await
        })
    }

    fn tls_post_json(&self, message: &Value, headers: &[(&str, &str)]) -> TestResponse {
        let body = serde_json::to_vec(message).expect("message must serialize");
        let raw = build_request("POST", "/mcp", self.addr, Some(TOKEN), headers, &body);
        self.tls_exchange(&raw)
    }
}

fn start_server(
    mode: HttpEndpointMode,
    backend: Arc<dyn McpBackend>,
    activity: Arc<McpActivity>,
) -> Result<HttpEndpointServer, String> {
    HttpEndpointServer::start(
        HttpEndpointConfig {
            mode,
            bearer_token: TOKEN.to_string(),
            limits: McpLimits::default(),
        },
        backend,
        activity,
    )
}

fn start_error(mode: HttpEndpointMode) -> String {
    let fake = FakeBackend::new();
    let backend: Arc<dyn McpBackend> = Arc::new(fake);
    let activity = Arc::new(McpActivity::new());
    match start_server(mode, backend, activity) {
        Ok(_) => panic!("the endpoint must reject an invalid LAN configuration"),
        Err(error) => error,
    }
}

#[test]
fn lan_https_serves_modern_flow_over_tls() {
    let test = LanTestServer::start();
    assert_eq!(
        test.server.url(),
        format!("https://127.0.0.1:{}/mcp", test.addr.port())
    );

    let discover = test.tls_post_json(
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": modern_meta() }
        }),
        &[],
    );
    assert_eq!(discover.status, 200, "{:?}", discover.body);
    assert_eq!(discover.json()["result"]["ttlMs"], 0);

    let list = test.tls_post_json(
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "_meta": modern_meta() }
        }),
        &[],
    );
    assert_eq!(list.status, 200, "{:?}", list.body);
    assert!(
        list.json()["result"]["tools"]
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == "list_hosts"))
    );

    let call = test.tls_post_json(
        &call_request(3, "list_hosts", json!({}), Some(modern_meta())),
        &[],
    );
    assert_eq!(call.status, 200, "{:?}", call.body);
    assert_eq!(
        call.json()["result"]["structuredContent"]["hosts"][0]["id"],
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
fn lan_https_rejects_plaintext_http() {
    let test = LanTestServer::start();
    let raw = build_request("POST", "/mcp", test.addr, Some(TOKEN), &[], b"{}");
    let mut stream = TcpStream::connect(test.addr).expect("connect to the HTTPS endpoint");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("set write timeout");
    stream.write_all(&raw).expect("write plaintext request");
    stream.flush().expect("flush plaintext request");
    let mut buffer = Vec::new();
    let _ = stream.read_to_end(&mut buffer);
    let text = String::from_utf8_lossy(&buffer);
    assert!(
        !text.contains("HTTP/"),
        "plaintext request must not receive an HTTP response: {text:?}"
    );
}

#[test]
fn lan_https_rejects_client_that_does_not_trust_local_ca() {
    let test = LanTestServer::start();
    let result = block_on(tls_connect(test.addr, untrusted_client_config()));
    assert!(
        result.is_err(),
        "a client with an empty root store must fail the TLS handshake"
    );
}

#[test]
fn lan_https_rejects_source_outside_allowed_cidrs() {
    let test = LanTestServer::start_with_allowed(&["192.0.2.0/24"]);
    let result = block_on(tls_connect(test.addr, Arc::clone(&test.client_config)));
    assert!(
        result.is_err(),
        "a source address outside the allowlist must be dropped before TLS"
    );
}

#[test]
fn lan_https_start_rejects_unspecified_bind_and_empty_cidrs() {
    let dir = TestTempDir::new();
    let tls_config = test_tls_config(dir.path(), IpAddr::from([127, 0, 0, 1]));
    let allowed_cidrs = vec![parse_cidr("127.0.0.0/8").expect("valid test CIDR")];

    for bind_addr in [
        IpAddr::from([0, 0, 0, 0]),
        IpAddr::from([0, 0, 0, 0, 0, 0, 0, 0]),
    ] {
        let error = start_error(HttpEndpointMode::LanHttps {
            bind_addr,
            port: 0,
            tls_config: Arc::clone(&tls_config),
            allowed_cidrs: allowed_cidrs.clone(),
        });
        assert!(error.contains("every interface"), "{error}");
    }

    let error = start_error(HttpEndpointMode::LanHttps {
        bind_addr: IpAddr::from([127, 0, 0, 1]),
        port: 0,
        tls_config,
        allowed_cidrs: Vec::new(),
    });
    assert!(error.contains("At least one"), "{error}");
}

#[test]
fn lan_https_rejects_bad_host_and_origin() {
    let test = LanTestServer::start();
    let body = b"{}";
    let bad_host = test.tls_exchange(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Host", "evil.example:3847")],
        body,
    ));
    assert_eq!(bad_host.status, 403);

    let bad_origin = test.tls_exchange(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Origin", "https://evil.example")],
        body,
    ));
    assert_eq!(bad_origin.status, 403);

    let localhost = test.tls_exchange(&build_request(
        "POST",
        "/mcp",
        test.addr,
        Some(TOKEN),
        &[("Host", &format!("localhost:{}", test.addr.port()))],
        body,
    ));
    assert_ne!(localhost.status, 403, "localhost must be accepted");
}
