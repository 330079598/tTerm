//! Bridge end-to-end, offline behavior and configuration parsing tests.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tterm_core::config::mcp_file::{McpLimits, McpSettings};
use tterm_core::mcp::{ClientNarrowing, McpAccessLevel};
use tterm_platform::native::single_instance;

use super::BridgeConfig;
use super::config::ENV_MAX_ACCESS;
use super::offline::{DISABLED_MESSAGE, NOT_RUNNING_MESSAGE};
use super::run_with_io;
use crate::backend::McpBackend;
use crate::backend::fake::FakeBackend;
use crate::backend::fake::support::test_host;
use crate::endpoint;
use crate::test_support::{call_request, initialize_request};
use tterm_core::mcp::{ENV_SESSION_NONCE, ENV_TAB_ID};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn test_dir(label: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let name = format!("tterm-mcp-bridge-{label}-{}-{n}", std::process::id());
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
    format!("tterm-br-{label}-{}-{n}", std::process::id())
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

fn config(identifier: &str, ipc_dir: &Path) -> BridgeConfig {
    BridgeConfig {
        config_dir: ipc_dir.join("config"),
        identifier: identifier.to_string(),
        ipc_dir: ipc_dir.to_path_buf(),
        narrowing: ClientNarrowing::default(),
        tab_context: None,
        parent_pid: Some(12000),
        parent_name: Some("claude".to_string()),
    }
}

struct BridgeProcess {
    input: std::io::PipeWriter,
    lines: std::sync::mpsc::Receiver<String>,
    handle: Option<std::thread::JoinHandle<i32>>,
}

impl BridgeProcess {
    fn start(config: BridgeConfig) -> Self {
        let (input_read, input_write) = std::io::pipe().expect("the test can create a pipe");
        let (output_read, output_write) = std::io::pipe().expect("the test can create a pipe");
        let handle = std::thread::spawn(move || run_with_io(config, input_read, output_write));
        let (line_tx, line_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(output_read);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
                        if line_tx.send(trimmed).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        Self {
            input: input_write,
            lines: line_rx,
            handle: Some(handle),
        }
    }

    fn send(&mut self, value: &Value) {
        let line = serde_json::to_string(value).expect("message serializes");
        self.input
            .write_all(line.as_bytes())
            .expect("bridge input write");
        self.input.write_all(b"\n").expect("bridge input newline");
        self.input.flush().expect("bridge input flush");
    }

    fn recv(&mut self) -> Value {
        let line = self
            .lines
            .recv_timeout(Duration::from_secs(5))
            .expect("timed out waiting for the bridge output");
        serde_json::from_str(&line).expect("bridge output must be JSON")
    }

    fn wait_exit(mut self) -> i32 {
        drop(self.input);
        self.handle
            .take()
            .expect("bridge handle")
            .join()
            .expect("bridge thread")
    }
}

fn basic_fake() -> FakeBackend {
    let fake = FakeBackend::new();
    fake.add_host(test_host("host-1", "prod-web-1", McpAccessLevel::Confirm));
    fake
}

fn start_endpoint(identifier: &str, dir: &Path, fake: &FakeBackend) -> endpoint::EndpointServer {
    let backend: Arc<dyn McpBackend> = Arc::new(fake.clone());
    endpoint::start(identifier, dir, backend, McpLimits::default())
        .expect("the endpoint must start")
}

#[test]
fn bridge_end_to_end_initialize_list_and_call() {
    let dir = test_dir("e2e");
    let id = identifier("e2e");
    let fake = basic_fake();
    let mut server = start_endpoint(&id, &dir, &fake);
    let mut bridge = BridgeProcess::start(config(&id, &dir));

    bridge.send(&initialize_request(1, "2025-06-18"));
    let init = bridge.recv();
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

    bridge.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    bridge.send(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let list = bridge.recv();
    assert_eq!(list["id"], 2);
    let tools = list["result"]["tools"]
        .as_array()
        .expect("tools must be an array");
    assert!(tools.iter().any(|tool| tool["name"] == "list_hosts"));

    bridge.send(&call_request(3, "list_hosts", json!({}), None));
    let call = bridge.recv();
    assert_eq!(call["id"], 3);
    assert!(call["result"].get("isError").is_none());
    assert_eq!(
        call["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );

    assert_eq!(bridge.wait_exit(), 0);
    server.stop();
    cleanup(&dir);
}

#[test]
fn offline_bridge_answers_with_static_tools_and_actionable_errors() {
    let dir = test_dir("offline");
    let id = identifier("offline");
    let mut bridge = BridgeProcess::start(config(&id, &dir));

    bridge.send(&initialize_request(1, "2025-06-18"));
    let init = bridge.recv();
    assert_eq!(init["id"], 1);
    let instructions = init["result"]["instructions"]
        .as_str()
        .expect("instructions must be a string");
    assert!(
        instructions.contains(NOT_RUNNING_MESSAGE),
        "instructions must explain the missing application: {instructions}"
    );

    bridge.send(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let list = bridge.recv();
    assert_eq!(list["id"], 2);
    let tools = list["result"]["tools"]
        .as_array()
        .expect("tools must be an array");
    assert!(!tools.is_empty(), "offline tools/list must not be empty");
    assert!(tools.iter().any(|tool| tool["name"] == "list_hosts"));

    bridge.send(&call_request(3, "list_hosts", json!({}), None));
    let call = bridge.recv();
    assert_eq!(call["id"], 3);
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(call["result"]["content"][0]["text"], NOT_RUNNING_MESSAGE);
    assert_eq!(bridge.wait_exit(), 0);
    cleanup(&dir);
}

#[test]
fn offline_bridge_answers_modern_discover_and_tools_list_with_cache_hints() {
    let dir = test_dir("offline-modern");
    let id = identifier("offline-modern");
    let mut bridge = BridgeProcess::start(config(&id, &dir));
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "opencode", "version": "2.7.0" }
    });

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": { "_meta": meta }
    }));
    let discover = bridge.recv();
    assert_eq!(discover["id"], 1);
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(discover["result"]["ttlMs"], 0);
    assert_eq!(discover["result"]["cacheScope"], "private");

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": { "_meta": meta }
    }));
    let list = bridge.recv();
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["resultType"], "complete");
    assert_eq!(list["result"]["ttlMs"], 0);
    assert_eq!(list["result"]["cacheScope"], "private");
    assert!(
        list["result"]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );
    assert_eq!(bridge.wait_exit(), 0);
    cleanup(&dir);
}

#[test]
fn offline_bridge_reports_disabled_when_the_application_is_running() {
    let dir = test_dir("disabled");
    let id = identifier("disabled");
    let single = single_instance::endpoint_path_for(&id, &dir);
    if let Some(parent) = single.parent() {
        std::fs::create_dir_all(parent).expect("single-instance folder must exist");
    }
    std::fs::write(&single, b"stale\n").expect("the marker file must be writable");
    let mut bridge = BridgeProcess::start(config(&id, &dir));

    bridge.send(&initialize_request(1, "2025-06-18"));
    let init = bridge.recv();
    let instructions = init["result"]["instructions"]
        .as_str()
        .expect("instructions must be a string");
    assert!(
        instructions.contains(DISABLED_MESSAGE),
        "instructions must explain the disabled switch: {instructions}"
    );

    bridge.send(&call_request(2, "list_hosts", json!({}), None));
    let call = bridge.recv();
    assert_eq!(call["result"]["isError"], true);
    assert_eq!(call["result"]["content"][0]["text"], DISABLED_MESSAGE);
    assert_eq!(bridge.wait_exit(), 0);
    let _ = std::fs::remove_file(&single);
    cleanup(&dir);
}

#[test]
fn offline_bridge_watches_for_the_endpoint_and_switches_online() {
    let dir = test_dir("watch");
    let id = identifier("watch");
    let mut bridge = BridgeProcess::start(config(&id, &dir));
    bridge.send(&initialize_request(1, "2025-06-18"));
    let init = bridge.recv();
    assert_eq!(init["id"], 1);

    let fake = basic_fake();
    let mut server = start_endpoint(&id, &dir, &fake);
    let notification = bridge.recv();
    assert_eq!(notification["method"], "notifications/tools/list_changed");

    bridge.send(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let list = bridge.recv();
    assert_eq!(list["id"], 2);
    assert!(
        list["result"]["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty())
    );

    bridge.send(&call_request(3, "list_hosts", json!({}), None));
    let call = bridge.recv();
    assert_eq!(call["id"], 3);
    assert_eq!(
        call["result"]["structuredContent"]["hosts"][0]["id"],
        "host-1"
    );
    assert_eq!(bridge.wait_exit(), 0);
    server.stop();
    cleanup(&dir);
}

#[test]
fn narrowing_flags_and_environment_combine() {
    let args = vec![
        "--mcp".to_string(),
        "--read-only".to_string(),
        "--group".to_string(),
        "staging".to_string(),
        "--group=prod".to_string(),
    ];
    let env = |key: &str| match key {
        ENV_MAX_ACCESS => Some("trusted".to_string()),
        ENV_TAB_ID => Some("tab-1".to_string()),
        ENV_SESSION_NONCE => Some("7".to_string()),
        _ => None,
    };
    let parsed = BridgeConfig::from_args_with_env(
        "test".to_string(),
        PathBuf::from("/tmp"),
        PathBuf::from("/tmp/config"),
        &args,
        env,
    )
    .expect("the flags and environment must parse");
    assert_eq!(parsed.narrowing.max_access, Some(McpAccessLevel::ReadOnly));
    assert_eq!(parsed.narrowing.groups, vec!["staging", "prod"]);
    let context = parsed.tab_context.expect("tab context must be parsed");
    assert_eq!(context.tab_id, "tab-1");
    assert_eq!(context.session_nonce, Some(7));
}

#[test]
fn invalid_group_flag_and_access_value_are_rejected() {
    let args = vec!["--group".to_string()];
    let none = |_key: &str| None;
    assert!(
        BridgeConfig::from_args_with_env(
            "test".to_string(),
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/config"),
            &args,
            none,
        )
        .is_err()
    );
    let args = Vec::new();
    let bad_env = |key: &str| (key == ENV_MAX_ACCESS).then(|| "superuser".to_string());
    assert!(
        BridgeConfig::from_args_with_env(
            "test".to_string(),
            PathBuf::from("/tmp"),
            PathBuf::from("/tmp/config"),
            &args,
            bad_env,
        )
        .is_err()
    );
}

#[test]
fn offline_bridge_serves_resources_and_prompts_and_reports_read_unavailable() {
    let dir = test_dir("offline-resources");
    let id = identifier("offline-resources");
    let mut bridge = BridgeProcess::start(config(&id, &dir));

    bridge.send(&initialize_request(1, "2025-11-25"));
    let init = bridge.recv();
    assert_eq!(init["id"], 1);
    assert_eq!(
        init["result"]["capabilities"]["resources"]["subscribe"],
        true
    );
    assert_eq!(
        init["result"]["capabilities"]["prompts"]["listChanged"],
        false
    );

    for (id, method, field) in [
        (2, "resources/list", "resources"),
        (3, "resources/templates/list", "resourceTemplates"),
        (4, "prompts/list", "prompts"),
    ] {
        bridge.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method }));
        let response = bridge.recv();
        assert_eq!(response["id"], id);
        assert!(response["result"].get("ttlMs").is_none());
        assert!(response["result"].get("cacheScope").is_none());
        assert!(
            response["result"][field]
                .as_array()
                .is_some_and(|items| !items.is_empty()),
            "{method}"
        );
    }

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "prompts/get",
        "params": {
            "name": "analyze_terminal_error",
            "arguments": {}
        }
    }));
    let prompt = bridge.recv();
    assert_eq!(prompt["id"], 5);
    assert!(
        prompt["result"]["messages"][0]["content"]["text"]
            .as_str()
            .is_some_and(|text| text.contains("read_session"))
    );

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 6,
        "method": "resources/read",
        "params": { "uri": "tterm://hosts" }
    }));
    let read = bridge.recv();
    assert_eq!(read["id"], 6);
    assert_eq!(read["result"]["isError"], true);
    assert_eq!(read["result"]["content"][0]["text"], NOT_RUNNING_MESSAGE);
    for (id, method) in [(7, "resources/subscribe"), (8, "resources/unsubscribe")] {
        bridge.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": { "uri": "tterm://sessions/tab-1/screen" }
        }));
        let response = bridge.recv();
        assert_eq!(response["id"], id);
        assert_eq!(response["result"]["isError"], true, "{method}: {response}");
        assert_eq!(
            response["result"]["content"][0]["text"],
            NOT_RUNNING_MESSAGE
        );
    }
    assert_eq!(bridge.wait_exit(), 0);
    cleanup(&dir);
}

#[test]
fn offline_bridge_modern_resource_and_prompt_lists_include_cache_hints() {
    let dir = test_dir("offline-modern-resources");
    let id = identifier("offline-modern-resources");
    let mut bridge = BridgeProcess::start(config(&id, &dir));
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "opencode", "version": "2.7.0" }
    });

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": { "_meta": meta }
    }));
    let discover = bridge.recv();
    assert_eq!(
        discover["result"]["capabilities"]["resources"]["subscribe"],
        false
    );
    assert_eq!(
        discover["result"]["capabilities"]["prompts"]["listChanged"],
        false
    );

    for (id, method, field) in [
        (2, "resources/list", "resources"),
        (3, "resources/templates/list", "resourceTemplates"),
        (4, "prompts/list", "prompts"),
    ] {
        bridge.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": { "_meta": meta }
        }));
        let response = bridge.recv();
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

    bridge.send(&json!({
        "jsonrpc": "2.0",
        "id": 5,
        "method": "prompts/get",
        "params": {
            "name": "diagnose_disk_full",
            "arguments": { "host": "host-1" },
            "_meta": meta
        }
    }));
    let prompt = bridge.recv();
    assert_eq!(prompt["id"], 5);
    assert_eq!(prompt["result"]["resultType"], "complete");
    assert_eq!(bridge.wait_exit(), 0);
    cleanup(&dir);
}

#[test]
fn offline_bridge_rejects_resource_and_prompt_methods_before_the_handshake() {
    let dir = test_dir("offline-uninitialized");
    let id = identifier("offline-uninitialized");
    let mut bridge = BridgeProcess::start(config(&id, &dir));
    for (id, method, params) in [
        (1, "resources/list", json!({})),
        (2, "resources/templates/list", json!({})),
        (3, "resources/read", json!({ "uri": "tterm://hosts" })),
        (4, "prompts/list", json!({})),
        (
            5,
            "prompts/get",
            json!({ "name": "diagnose_disk_full", "arguments": { "host": "host-1" } }),
        ),
        (
            6,
            "resources/subscribe",
            json!({ "uri": "tterm://sessions/tab-1/screen" }),
        ),
        (
            7,
            "resources/unsubscribe",
            json!({ "uri": "tterm://sessions/tab-1/screen" }),
        ),
    ] {
        bridge.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        let response = bridge.recv();
        assert_eq!(response["id"], id);
        assert_eq!(response["error"]["code"], -32600, "{method}: {response}");
    }
    assert_eq!(bridge.wait_exit(), 0);
    cleanup(&dir);
}

#[test]
fn launch_from_settings_is_opt_in_and_only_once() {
    let mut settings = McpSettings::default();
    assert!(!super::launch::should_launch_from_settings(
        &settings, false
    ));
    settings.allow_launch_from_bridge = true;
    assert!(super::launch::should_launch_from_settings(&settings, false));
    assert!(!super::launch::should_launch_from_settings(&settings, true));
}

#[test]
fn large_responses_and_oversized_input_do_not_disconnect_stdio() {
    let dir = test_dir("wire-size");
    let id = identifier("wire-size");
    let fake = basic_fake();
    let text = "文件".repeat(140_000);
    fake.set_sftp_read_result(crate::tools::sftp::SftpReadResult {
        path: "/large".into(),
        offset: 0,
        text: text.clone(),
        bytes_read: text.len() as u64,
        truncated: false,
    });
    let mut server = start_endpoint(&id, &dir, &fake);
    let mut bridge = BridgeProcess::start(config(&id, &dir));
    bridge.send(&initialize_request(1, "2025-11-25"));
    assert_eq!(bridge.recv()["id"], 1);
    bridge.send(&call_request(
        2,
        "sftp_read",
        json!({"host":"host-1","path":"/large","max_bytes":1048576}),
        None,
    ));
    let response = bridge.recv();
    assert_eq!(response["result"]["structuredContent"]["text"], text);
    bridge.send(&json!({"jsonrpc":"2.0","method":"ping","id":3,"extra":"x".repeat(crate::protocol::MAX_LINE_BYTES)}));
    assert_eq!(bridge.recv()["error"]["code"], -32600);
    bridge.send(&json!({"jsonrpc":"2.0","method":"ping","id":4}));
    assert_eq!(bridge.recv()["id"], 4);
    assert_eq!(bridge.wait_exit(), 0);
    server.stop();
    cleanup(&dir);
}
