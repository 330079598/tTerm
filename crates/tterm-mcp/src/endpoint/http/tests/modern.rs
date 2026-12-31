//! Cross-request job ownership, quotas and live Streamable HTTP tests.

use super::*;
use std::io::{BufRead, BufReader};

fn tool(server: &TestServer, name: &str, args: Value) -> Value {
    server
        .post_json(&call_request(1, name, args, Some(modern_meta())), &[])
        .json()["result"]
        .clone()
}

#[test]
fn jobs_follow_the_authenticated_listener_across_posts_and_stop_on_rotation() {
    let fake = FakeBackend::new();
    fake.set_hold_jobs(true);
    let mut first = TestServer::with_backend(fake.clone(), McpLimits::default());
    let other = TestServer::with_backend(fake.clone(), McpLimits::default());
    let list = first
        .post_json(
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":modern_meta()}}),
            &[],
        )
        .json();
    for name in tterm_core::mcp::JOB_TOOL_NAMES {
        assert!(
            list["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["name"] == name)
        );
    }
    let args = json!({"host":"host-1","command":"build"});
    let started = tool(&first, "start_job", args.clone());
    let id = started["structuredContent"]["job_id"].as_str().unwrap();
    let job = json!({"job_id":id});
    assert_eq!(fake.cancelled_jobs(), 0);
    for name in ["get_job", "cancel_job"] {
        assert_eq!(tool(&other, name, job.clone())["isError"], true);
    }
    fake.push_job_output(id, "progress", "").unwrap();
    let poll = tool(&first, "get_job", job.clone());
    assert_eq!(poll["structuredContent"]["stdout"], "progress");
    assert_eq!(
        tool(&first, "cancel_job", job)["structuredContent"]["status"],
        "cancelled"
    );
    let other_job = tool(&other, "start_job", args.clone());
    let live = tool(&first, "start_job", args);
    assert!(live["structuredContent"]["job_id"].is_string());
    first.server.stop();
    assert_eq!(fake.cancelled_jobs(), 2);
    assert_eq!(
        tool(&other, "get_job", other_job["structuredContent"].clone())["structuredContent"]["status"],
        "running"
    );
}

#[test]
fn headers_must_match_the_rpc_before_dispatch() {
    let server = TestServer::start();
    let msg = call_request(2, "list_hosts", json!({}), Some(modern_meta()));
    for (version, method, name) in [
        ("2026-07-28", "ping", "list_hosts"),
        ("2026-07-28", "tools/call", "get_host"),
        ("2025-11-25", "tools/call", "list_hosts"),
    ] {
        let response = server.post_json(
            &msg,
            &[
                ("Mcp-Method", method),
                ("Mcp-Name", name),
                ("Mcp-Protocol-Version", version),
            ],
        );
        assert_eq!(response.status, 400);
        assert_eq!(response.json()["error"]["code"], -32020);
    }
    assert!(server.fake.authorize_calls().is_empty());
    let response = server.post_json(
        &msg,
        &[
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "=?base64?bGlzdF9ob3N0cw==?="),
            ("Mcp-Protocol-Version", "2026-07-28"),
        ],
    );
    assert_eq!(response.status, 200);
    let init =
        json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"_meta":modern_meta()}});
    let response = server.post_json(&init, &[]);
    assert_eq!(response.status, 404);
    assert!(response.header("mcp-session-id").is_none());
    assert!(server.server.clients().is_empty());
    let unknown =
        json!({"jsonrpc":"2.0","id":3,"method":"missing","params":{"_meta":modern_meta()}});
    let response = server.post_json(&unknown, &[]);
    assert_eq!(response.status, 404);
    assert_eq!(response.json()["error"]["code"], -32601);
}

fn stream(server: &TestServer, request: Value) -> BufReader<TcpStream> {
    stream_with_headers(server, request, &[])
}

fn stream_with_headers(
    server: &TestServer,
    request: Value,
    extra: &[(&str, &str)],
) -> BufReader<TcpStream> {
    let mut tcp = TcpStream::connect(server.addr).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    let bytes = build_request(
        "POST",
        "/mcp",
        server.addr,
        Some(TOKEN),
        extra,
        &serde_json::to_vec(&request).unwrap(),
    );
    tcp.write_all(&bytes).unwrap();
    let mut stream = BufReader::new(tcp);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(stream.read_line(&mut headers).unwrap() > 0);
    }
    assert!(
        headers.contains("Content-Type: text/event-stream"),
        "{headers}"
    );
    stream
}

fn event(input: &mut BufReader<TcpStream>) -> Value {
    let mut line = String::new();
    assert!(input.read_line(&mut line).unwrap() > 0);
    let data = line.strip_prefix("data: ").unwrap();
    let frame = serde_json::from_str(data.trim()).unwrap();
    assert_eq!(input.read_line(&mut String::new()).unwrap(), 1);
    frame
}

#[test]
fn progress_stream_disconnect_cancels_the_originating_request() {
    let server = TestServer::start();
    server.fake.set_hold_run_command(true);
    let mut meta = modern_meta();
    meta["progressToken"] = json!("watch");
    let mut input = stream(
        &server,
        call_request(
            5,
            "run_command",
            json!({"host":"host-1","command":"build"}),
            Some(meta),
        ),
    );
    let event = event(&mut input);
    assert_eq!(event["method"], "notifications/progress");
    assert_eq!(event["params"]["progressToken"], "watch");
    assert!(wait_until(
        || server.fake.started_run_commands() == 1,
        Duration::from_secs(2)
    ));
    drop(input);
    assert!(wait_until(
        || server.fake.cancelled_run_commands() == 1,
        Duration::from_secs(2)
    ));
}
