//! End-to-end protocol compatibility tests over the real bridge binary and remote transports.
mod common;
use common::{E2eBackend, SessionReadApproval};
use rustls_pki_types::{CertificateDer, ServerName, pem::PemObject};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::{
    thread,
    time::{Duration, UNIX_EPOCH},
};
use tterm_core::config::mcp_file::McpLimits;
use tterm_core::mcp::cidr::parse_cidr;
use tterm_core::mcp::remote_tls::{
    build_rustls_server_config_in, ca_cert_path, generate_local_ca_and_server_cert_in,
};
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::activity::McpActivity;
use tterm_mcp::endpoint::http::{HttpEndpointConfig, HttpEndpointMode, HttpEndpointServer};
use tterm_mcp::endpoint::{self, EndpointServer};
type Tls = Arc<rustls::ClientConfig>;
const TOKEN: &str = "remote-test-token";
const HOSTS: &str = "tterm://hosts";
const SCREEN: &str = "tterm://sessions/tab-1/screen";
const CHANGED: &str = "notifications/tools/list_changed";
fn scope(label: &str) -> (PathBuf, String) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::SeqCst);
    let name = format!("mcp-e2e-{label}-{}-{id}", std::process::id());
    #[cfg(unix)]
    let dir = PathBuf::from("/tmp").join(&name);
    #[cfg(not(unix))]
    let dir = std::env::temp_dir().join(&name);
    std::fs::create_dir_all(&dir).unwrap();
    (dir, format!("mcp-id-{label}-{}-{id}", std::process::id()))
}
fn start_endpoint(id: &str, dir: &Path, backend: E2eBackend) -> EndpointServer {
    let backend: Arc<dyn McpBackend> = Arc::new(backend);
    endpoint::start(id, dir, backend, McpLimits::default()).unwrap()
}
struct BridgeClient(Child, Option<ChildStdin>, Receiver<String>);
impl BridgeClient {
    fn start(id: &str, dir: &Path) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tterm-mcp"));
        command
            .args(["--mcp"])
            .env("TTERM_MCP_IDENTIFIER", id)
            .env("TTERM_MCP_CACHE_DIR", dir)
            .env_remove("TTERM_MCP_MAX_ACCESS")
            .env_remove("TTERM_TAB_ID")
            .env_remove("TTERM_SESSION_NONCE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let stdin = Some(child.stdin.take().unwrap());
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self(child, stdin, lines)
    }
    fn send(&mut self, value: &Value) {
        let stdin = self.1.as_mut().unwrap();
        writeln!(stdin, "{value}").unwrap();
        stdin.flush().unwrap();
    }
    fn recv(&mut self) -> Value {
        let line = self.2.recv_timeout(Duration::from_secs(10)).unwrap();
        serde_json::from_str(&line).unwrap()
    }
    fn recv_until(&mut self, predicate: impl Fn(&Value) -> bool) -> (Value, Vec<Value>) {
        let mut skipped = Vec::new();
        loop {
            let message = self.recv();
            if predicate(&message) {
                return (message, skipped);
            }
            skipped.push(message);
        }
    }
    fn request(&mut self, id: u64, method: &str, params: Value) -> (Value, Vec<Value>) {
        self.send(&rpc(id, method, params));
        self.recv_until(|m| m["id"].as_u64() == Some(id))
    }
    fn wait_for(&mut self, method: &str) -> Value {
        self.recv_until(|m| m["method"].as_str() == Some(method)).0
    }
    fn finish(mut self) -> ExitStatus {
        self.1.take();
        for _ in 0..500 {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        panic!("bridge did not exit");
    }
}
fn rpc(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}
fn modern_meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/clientInfo":{"name":"e2e-client","version":"1.0"}})
}
fn modern_params(mut params: Value) -> Value {
    params["_meta"] = modern_meta();
    params
}
fn result(response: &Value) -> Value {
    assert!(response.get("error").is_none());
    response["result"].clone()
}
fn modern_list(c: &mut BridgeClient, id: u64, method: &str) -> Value {
    result(&c.request(id, method, json!({ "_meta": modern_meta() })).0)
}
fn modern_uri(c: &mut BridgeClient, id: u64, m: &str, u: &str) -> Value {
    let p = modern_params(json!({ "uri": u }));
    result(&c.request(id, m, p).0)
}
fn modern_call(c: &mut BridgeClient, id: u64, name: &str, arguments: Value) -> Value {
    let p = modern_params(json!({ "name": name, "arguments": arguments }));
    result(&c.request(id, "tools/call", p).0)
}
fn prompt_params(host: &str) -> Value {
    json!({ "name": "diagnose_disk_full", "arguments": { "host": host } })
}
fn modern_prompt(c: &mut BridgeClient, id: u64, host: &str) -> Value {
    let p = modern_params(prompt_params(host));
    result(&c.request(id, "prompts/get", p).0)
}
fn legacy_init() -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"client","version":"1.0"}}})
}
fn assert_list(value: &Value, key: &str) {
    assert_eq!(value["ttlMs"], 0);
    assert_eq!(value["cacheScope"], "private");
    assert!(value[key].as_array().is_some_and(|items| !items.is_empty()));
}
fn has_item(v: &Value, k: &str, f: &str, e: &str) -> bool {
    v[k].as_array().unwrap().iter().any(|i| i[f] == e)
}
fn prompt_has(p: &Value, n: &str) -> bool {
    let t = &p["messages"][0]["content"]["text"];
    t.as_str().unwrap().contains(n)
}
fn resource_json(resource: &Value) -> Value {
    serde_json::from_str(resource["contents"][0]["text"].as_str().unwrap()).unwrap()
}
fn host_ids(r: &Value) -> Vec<String> {
    let v = resource_json(r);
    let a = v["hosts"].as_array().unwrap();
    let mut ids = Vec::new();
    for i in a {
        ids.push(i["id"].as_str().unwrap().to_string());
    }
    ids
}
fn has_text(v: &Value, n: &str) -> bool {
    let t = &v["content"][0]["text"];
    t.as_str().is_some_and(|t| t.contains(n))
}
fn denied(value: &Value, needle: &str) {
    assert_eq!(value["isError"], true);
    assert!(has_text(value, needle));
}
fn modern_discover_call(c: &mut BridgeClient) {
    let d = modern_list(c, 1, "server/discover");
    assert_eq!(d["supportedVersions"][0], "2026-07-28");
    assert_eq!(d["capabilities"]["resources"]["subscribe"], true);
    assert!(d["capabilities"]["prompts"].is_object());
    assert_eq!(d["ttlMs"], 0);
    assert_eq!(d["cacheScope"], "private");
    let list = modern_list(c, 2, "tools/list");
    assert_list(&list, "tools");
    let mut meta = modern_meta();
    meta["progressToken"] = json!("test-progress");
    let p = json!({ "name": "run_command", "arguments": { "host": "web-1", "command": "echo hello" }, "_meta": meta });
    c.send(&rpc(3, "tools/call", p));
    let (response, notes) = c.recv_until(|m| m["id"].as_u64() == Some(3));
    let call = result(&response);
    assert_eq!(call["structuredContent"]["exit_status"], 0);
    assert_eq!(call["structuredContent"]["host"]["id"], "web-1");
    let out = call["structuredContent"]["stdout"].as_str().unwrap();
    assert!(out.contains("echo hello"));
    assert!(notes.iter().any(|m| m["method"] == "notifications/progress"
        && m["params"]["progressToken"] == "test-progress"));
}
fn modern_resources(c: &mut BridgeClient, backend: &E2eBackend) {
    let resources = modern_list(c, 4, "resources/list");
    assert_list(&resources, "resources");
    assert!(has_item(&resources, "resources", "uri", HOSTS));
    let templates = modern_list(c, 5, "resources/templates/list");
    assert_eq!(templates["ttlMs"], 0);
    let ids = host_ids(&modern_uri(c, 6, "resources/read", HOSTS));
    assert!(ids.contains(&"web-1".to_string()));
    assert!(ids.contains(&"prod-db".to_string()));
    assert!(!ids.contains(&"secret-host".to_string()));
    let metrics = modern_uri(c, 7, "resources/read", "tterm://hosts/web-1/metrics");
    assert_eq!(resource_json(&metrics)["uptime_secs"], 4242);
    let screen = modern_uri(c, 8, "resources/read", SCREEN);
    assert_eq!(screen["contents"][0]["text"], "initial screen output");
    for (id, method) in [(9, "resources/subscribe"), (10, "resources/unsubscribe")] {
        let reply = c
            .request(id, method, modern_params(json!({"uri":SCREEN})))
            .0;
        assert_eq!(reply["error"]["code"], -32601);
    }
    c.send(&rpc(
        16,
        "subscriptions/listen",
        modern_params(json!({
            "notifications": {"resourceSubscriptions":[SCREEN,SCREEN],"promptsListChanged":true}
        })),
    ));
    let ack = c.recv();
    assert_eq!(ack["method"], "notifications/subscriptions/acknowledged");
    assert_eq!(
        ack["params"]["notifications"],
        json!({"resourceSubscriptions":[SCREEN]})
    );
    assert_eq!(
        ack["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
        16
    );
    backend.set_screen("tab-1", "updated screen output");
    let update = c.recv();
    assert_eq!(update["method"], "notifications/resources/updated");
    assert_eq!(update["params"]["uri"], SCREEN);
    assert_eq!(update["params"]["_meta"], ack["params"]["_meta"]);
    c.send(&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":16}}));
    backend.set_session_read_approval(SessionReadApproval::Deny);
    let args = json!({ "session": "tab-1", "mode": "screen" });
    let read = modern_call(c, 11, "read_session", args);
    denied(&read, "denied");
    backend.set_session_read_approval(SessionReadApproval::Approve);
}
fn modern_prompts_shutdown(c: &mut BridgeClient, server: &mut EndpointServer) {
    let prompts = modern_list(c, 12, "prompts/list");
    assert_list(&prompts, "prompts");
    assert!(prompt_has(&modern_prompt(c, 13, "web-1"), "web-1"));
    let params = modern_params(json!({ "level": "debug" }));
    let logged = c.request(14, "logging/setLevel", params).0;
    result(&logged);
    c.send(&rpc(
        17,
        "subscriptions/listen",
        modern_params(json!({
            "notifications":{"toolsListChanged":true}
        })),
    ));
    assert_eq!(
        c.recv()["method"],
        "notifications/subscriptions/acknowledged"
    );
    server.notify_tools_changed();
    let note = c.recv();
    assert_eq!(note["method"], CHANGED);
    assert_eq!(
        note["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"],
        17
    );
    c.send(&json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":17}}));
    c.request(18, "ping", modern_params(json!({})));
    server.notify_tools_changed();
    let (_, notifications) = c.request(15, "ping", modern_params(json!({})));
    assert!(!notifications.iter().any(|n| n["method"] == CHANGED));
    server.stop();
    let log = c.wait_for("notifications/message");
    let data = log["params"]["data"].as_str().unwrap();
    assert!(data.contains("shutting down"));
}
#[test]
fn stdio_binary_modern_2026_07_28_end_to_end() {
    let (dir, id) = scope("modern");
    let backend = E2eBackend::new();
    let mut server = start_endpoint(&id, &dir, backend.clone());
    let mut client = BridgeClient::start(&id, &dir);
    modern_discover_call(&mut client);
    modern_resources(&mut client, &backend);
    modern_prompts_shutdown(&mut client, &mut server);
    assert!(client.finish().success());
}
fn legacy_online_flow(c: &mut BridgeClient) {
    c.send(&legacy_init());
    let (response, _) = c.recv_until(|m| m["id"].as_u64() == Some(1));
    let init = result(&response);
    assert_eq!(init["protocolVersion"], "2025-11-25");
    c.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    let list = result(&c.request(2, "tools/list", json!({})).0);
    assert!(list.get("ttlMs").is_none());
    assert!(list.get("cacheScope").is_none());
    assert!(has_item(&list, "tools", "name", "list_hosts"));
    let read = c.request(3, "resources/read", json!({ "uri": HOSTS })).0;
    let ids = host_ids(&result(&read));
    assert!(ids.contains(&"web-1".to_string()));
    assert!(ids.contains(&"prod-db".to_string()));
    assert!(!ids.contains(&"secret-host".to_string()));
    let p = result(&c.request(4, "prompts/get", prompt_params("web-1")).0);
    assert!(prompt_has(&p, "web-1"));
}
fn offline_flow(c: &mut BridgeClient) {
    let discover = modern_list(c, 1, "server/discover");
    assert_eq!(discover["supportedVersions"][0], "2026-07-28");
    assert_eq!(discover["ttlMs"], 0);
    assert_eq!(discover["cacheScope"], "private");
    assert_list(&modern_list(c, 2, "tools/list"), "tools");
    assert_list(&modern_list(c, 3, "resources/list"), "resources");
    assert_list(&modern_list(c, 4, "prompts/list"), "prompts");
    assert!(prompt_has(&modern_prompt(c, 5, "web-1"), "web-1"));
    let call = modern_call(c, 6, "list_hosts", json!({}));
    denied(&call, "is not running");
    denied(&modern_uri(c, 7, "resources/read", HOSTS), "is not running");
}
#[test]
fn stdio_binary_legacy_2025_11_25_and_offline_end_to_end() {
    let (dir, id) = scope("legacy");
    let backend = E2eBackend::new();
    let mut server = start_endpoint(&id, &dir, backend.clone());
    let mut client = BridgeClient::start(&id, &dir);
    legacy_online_flow(&mut client);
    result(
        &client
            .request(5, "resources/subscribe", json!({"uri":SCREEN}))
            .0,
    );
    backend.set_screen("tab-1", "legacy screen update");
    assert_eq!(
        client.wait_for("notifications/resources/updated")["params"]["uri"],
        SCREEN
    );
    result(
        &client
            .request(6, "resources/unsubscribe", json!({"uri":SCREEN}))
            .0,
    );
    server.notify_tools_changed();
    client.wait_for(CHANGED);
    assert!(client.finish().success());
    server.stop();
    let _ = std::fs::remove_dir_all(&dir);
    let (offline_dir, offline_id) = scope("offline");
    let mut offline = BridgeClient::start(&offline_id, &offline_dir);
    offline_flow(&mut offline);
    assert!(offline.finish().success());
}
struct Http(u16, Option<String>, Vec<u8>);
impl Http {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.2).unwrap()
    }
}
fn build_request(method: &str, addr: SocketAddr, session: Option<&str>, body: &[u8]) -> Vec<u8> {
    let session = match session {
        Some(id) => format!("Mcp-Session-Id: {id}\r\n"),
        None => String::new(),
    };
    let mut extra = String::new();
    if let Ok(msg) = serde_json::from_slice::<Value>(body)
        && msg["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"].is_string()
    {
        let rpc = msg["method"].as_str().unwrap();
        extra = format!(
            "MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: {rpc}\r\nAccept: application/json, text/event-stream\r\n"
        );
        let params = &msg["params"];
        if let Some(name) = params
            .get("name")
            .or_else(|| params.get("uri"))
            .and_then(Value::as_str)
        {
            extra.push_str(&format!("Mcp-Name: {name}\r\n"));
        }
    }
    let head = format!(
        "{method} /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {}\r\n{session}{extra}\r\n",
        addr.port(),
        body.len()
    );
    let mut raw = head.into_bytes();
    raw.extend_from_slice(body);
    raw
}
fn parse_http(raw: &[u8]) -> Http {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = std::str::from_utf8(&raw[..split]).unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let session = head
        .split("\r\n")
        .find_map(|l| l.strip_prefix("Mcp-Session-Id: "));
    Http(
        status,
        session.map(str::to_string),
        raw[split + 4..].to_vec(),
    )
}
trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}
fn exchange(addr: SocketAddr, tls: Option<&Tls>, raw: &[u8]) -> Http {
    let tcp = TcpStream::connect(addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut stream: Box<dyn ReadWrite> = match tls {
        Some(config) => {
            let name = ServerName::try_from("127.0.0.1".to_string()).unwrap();
            let conn = rustls::ClientConnection::new(Arc::clone(config), name).unwrap();
            Box::new(rustls::StreamOwned::new(conn, tcp))
        }
        None => Box::new(tcp),
    };
    stream.write_all(raw).unwrap();
    stream.flush().unwrap();
    let mut buffer = Vec::new();
    let _ = stream.read_to_end(&mut buffer);
    parse_http(&buffer)
}
fn post_value(addr: SocketAddr, tls: Option<&Tls>, session: Option<&str>, value: &Value) -> Http {
    let body = serde_json::to_vec(value).unwrap();
    exchange(addr, tls, &build_request("POST", addr, session, &body))
}
fn post_rpc(addr: SocketAddr, tls: Option<&Tls>, session: Option<&str>, message: &Value) -> Value {
    let response = post_value(addr, tls, session, message);
    assert_eq!(response.0, 200);
    result(&response.json())
}
fn start_http(mode: HttpEndpointMode, backend: &E2eBackend) -> HttpEndpointServer {
    let c = HttpEndpointConfig {
        mode,
        bearer_token: TOKEN.into(),
        limits: Default::default(),
    };
    HttpEndpointServer::start(c, Arc::new(backend.clone()), Arc::new(McpActivity::new())).unwrap()
}
fn tls_config(dir: &Path) -> Tls {
    let pem = std::fs::read_to_string(ca_cert_path(dir)).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    let der = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    roots.add(der).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap();
    let config = builder.with_root_certificates(roots).with_no_client_auth();
    Arc::new(config)
}
fn start_lan(backend: &E2eBackend, dir: &Path) -> (HttpEndpointServer, Tls) {
    let bind_addr = IpAddr::from([127, 0, 0, 1]);
    let m = generate_local_ca_and_server_cert_in(dir, bind_addr).unwrap();
    let now = UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    let (tls, _) = build_rustls_server_config_in(dir, Some(&m.fingerprint_sha256), now).unwrap();
    let mode = HttpEndpointMode::LanHttps {
        bind_addr,
        port: 0,
        tls_config: tls,
        allowed_cidrs: vec![parse_cidr("127.0.0.0/8").unwrap()],
    };
    (start_http(mode, backend), tls_config(dir))
}
fn loopback_flow(addr: SocketAddr, server: &HttpEndpointServer) {
    let init = post_value(addr, None, None, &legacy_init());
    assert_eq!(init.0, 200);
    assert_eq!(init.json()["result"]["protocolVersion"], "2025-11-25");
    let session = init.1.unwrap();
    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    assert_eq!(post_value(addr, None, Some(&session), &note).0, 202);
    let p = |id: u64, method: &str, params: Value| {
        post_rpc(addr, None, Some(&session), &rpc(id, method, params))
    };
    let list = p(2, "tools/list", json!({}));
    assert!(list.get("ttlMs").is_none());
    assert!(has_item(&list, "tools", "name", "list_hosts"));
    let resources = p(3, "resources/list", json!({}));
    assert!(has_item(&resources, "resources", "uri", HOSTS));
    let read = p(4, "resources/read", json!({ "uri": HOSTS }));
    assert_eq!(host_ids(&read), vec!["web-1"]);
    let prompt = p(5, "prompts/get", prompt_params("web-1"));
    assert!(prompt_has(&prompt, "web-1"));
    let delete = build_request("DELETE", addr, Some(&session), b"");
    assert_eq!(exchange(addr, None, &delete).0, 204);
    assert!(server.clients().is_empty());
}
fn lan_tool(addr: SocketAddr, tls: &Tls, id: u64, a: Value) -> Value {
    let p = modern_params(json!({ "name": "run_command", "arguments": a }));
    post_rpc(addr, Some(tls), None, &rpc(id, "tools/call", p))
}
fn lan_https_flow(addr: SocketAddr, tls: &Tls) {
    let m = |i: u64, m: &str, p: Value| post_rpc(addr, Some(tls), None, &rpc(i, m, p));
    let d = m(1, "server/discover", json!({ "_meta": modern_meta() }));
    assert_eq!(d["supportedVersions"][0], "2026-07-28");
    assert_eq!(d["ttlMs"], 0);
    assert_eq!(d["cacheScope"], "private");
    let list = m(2, "tools/list", json!({ "_meta": modern_meta() }));
    assert_list(&list, "tools");
    assert!(has_item(&list, "tools", "name", "list_hosts"));
    let res = m(3, "resources/list", json!({ "_meta": modern_meta() }));
    assert_list(&res, "resources");
    assert!(has_item(&res, "resources", "uri", HOSTS));
    let read = m(4, "resources/read", modern_params(json!({ "uri": HOSTS })));
    assert_eq!(host_ids(&read), vec!["web-1"]);
    let prompt = m(5, "prompts/get", modern_params(prompt_params("web-1")));
    assert!(prompt_has(&prompt, "web-1"));
    let lt = |i: u64, a: Value| lan_tool(addr, tls, i, a);
    let sudo = lt(6, json!({ "host": "web-1", "command": "id", "sudo": true }));
    denied(&sudo, "cannot use sudo elevation");
    let confirm = lt(7, json!({ "host": "web-1", "command": "id" }));
    denied(&confirm, "requires approval");
    let protected = lt(8, json!({ "host": "prod-db", "command": "id" }));
    denied(&protected, "prod-db");
}
#[test]
fn remote_loopback_http_and_lan_https_compat_and_hard_limits() {
    let backend = E2eBackend::new();
    let mut loopback = start_http(HttpEndpointMode::LoopbackHttp { port: 0 }, &backend);
    loopback_flow(loopback.listen_addr(), &loopback);
    loopback.stop();
    let (tls_dir, _) = scope("tls");
    let (mut lan, config) = start_lan(&backend, &tls_dir);
    lan_https_flow(lan.listen_addr(), &config);
    lan.stop();
    let _ = std::fs::remove_dir_all(&tls_dir);
}

#[cfg(unix)]
#[test]
fn standalone_bridge_uses_channel_settings_and_only_launches_when_enabled() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let (dir, _) = scope("launch");
    let binary = dir.join("tterm-mcp");
    fs::copy(env!("CARGO_BIN_EXE_tterm-mcp"), &binary).unwrap();
    let desktop = dir.join("tTerm");
    fs::write(
        &desktop,
        "#!/bin/sh\nprintf 'started' > \"$HOME/start-marker\"\n",
    )
    .unwrap();
    fs::set_permissions(&desktop, fs::Permissions::from_mode(0o700)).unwrap();
    #[cfg(target_os = "macos")]
    let config = dir.join("Library/Application Support");
    #[cfg(not(target_os = "macos"))]
    let config = dir.join(".config");
    let config = config.join(env!("TTERM_APP_IDENTIFIER"));
    fs::create_dir_all(&config).unwrap();
    for enabled in [false, true] {
        fs::write(
            config.join("mcp.json"),
            json!({"enabled":true,"allowLaunchFromBridge":enabled}).to_string(),
        )
        .unwrap();
        let output = Command::new(&binary)
            .arg("--mcp")
            .env("HOME", &dir)
            .env("XDG_CONFIG_HOME", dir.join(".config"))
            .env("XDG_CACHE_HOME", dir.join(".cache"))
            .env_remove("TTERM_MCP_IDENTIFIER")
            .env_remove("TTERM_MCP_CACHE_DIR")
            .env_remove("TTERM_MCP_MAX_ACCESS")
            .env_remove("TTERM_TAB_ID")
            .env_remove("TTERM_SESSION_NONCE")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            dir.join("start-marker").exists(),
            enabled,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    fs::remove_dir_all(dir).unwrap();
}
