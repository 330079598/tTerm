//! `--mcp` acceptance: the real binary answers offline on stdio without
//! starting a window, database or single-instance lock.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn mcp_flag_answers_offline_without_starting_the_app() {
    let exe = env!("CARGO_BIN_EXE_tterm-gpui");
    let instance = format!("{}", 1_000_000 + std::process::id());
    let mut child = Command::new(exe)
        .arg("--mcp")
        .env("TTERM_GPUI_CHECK_INSTANCE", instance)
        .env_remove("TTERM_MCP_MAX_ACCESS")
        .env_remove("TTERM_TAB_ID")
        .env_remove("TTERM_SESSION_NONCE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the app binary must start");
    let mut stdin = child.stdin.take().expect("child stdin");
    let stdout = child.stdout.take().expect("child stdout");
    let (line_tx, line_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        if reader.read_line(&mut line).is_ok() && !line.is_empty() {
            let _ = line_tx.send(line);
        }
    });
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0" }
        }
    });
    writeln!(stdin, "{initialize}").expect("write initialize");
    stdin.flush().expect("flush initialize");
    let line = match line_rx.recv_timeout(Duration::from_secs(20)) {
        Ok(line) => line,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the --mcp helper did not answer initialize: {error}");
        }
    };
    let response: Value = serde_json::from_str(&line).expect("response must be JSON");
    assert_eq!(response["id"], 1);
    let instructions = response["result"]["instructions"]
        .as_str()
        .expect("instructions must be a string");
    assert!(
        instructions.contains("is not running") || instructions.contains("is disabled"),
        "unexpected offline instructions: {instructions}"
    );
    drop(stdin);
    let status = child.wait().expect("wait for the bridge to exit");
    assert!(status.success(), "bridge exit status: {status:?}");
}
