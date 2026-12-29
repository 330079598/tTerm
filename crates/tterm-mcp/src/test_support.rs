//! In-memory duplex harness shared by the server and tool tests.

use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tterm_core::config::mcp_file::McpLimits;

use crate::backend::McpBackend;
use crate::backend::fake::FakeBackend;
use crate::protocol::PROTOCOL_VERSION_MODERN;
use crate::server::serve_connection;
use serde_json::json;

/// A test client connected to a real `serve_connection` task over duplex I/O.
pub(crate) struct TestConnection {
    write: WriteHalf<DuplexStream>,
    reader: BufReader<ReadHalf<DuplexStream>>,
    server: JoinHandle<Result<(), String>>,
}

impl TestConnection {
    /// Spawns a server connection against the fake backend with the limits.
    pub(crate) async fn start(fake: FakeBackend, limits: McpLimits) -> Self {
        let (client, server_stream) = tokio::io::duplex(256 * 1024);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, server_write) = tokio::io::split(server_stream);
        let backend: Arc<dyn McpBackend> = Arc::new(fake);
        let server = tokio::spawn(async move {
            serve_connection(BufReader::new(server_read), server_write, backend, limits).await
        });
        Self {
            write: client_write,
            reader: BufReader::new(client_read),
            server,
        }
    }

    /// Sends one JSON value as a newline-delimited message.
    pub(crate) async fn send(&mut self, message: Value) {
        let line = serde_json::to_string(&message).expect("message should serialize");
        self.send_raw(&line).await;
    }

    /// Sends one raw line without a trailing newline.
    pub(crate) async fn send_raw(&mut self, line: &str) {
        self.write
            .write_all(line.as_bytes())
            .await
            .expect("write should succeed");
        self.write
            .write_all(b"\n")
            .await
            .expect("write newline should succeed");
        self.write.flush().await.expect("flush should succeed");
    }

    /// Receives the next message, panicking on timeout or closed connection.
    pub(crate) async fn recv(&mut self) -> Value {
        let line = timeout(Duration::from_secs(2), self.recv_line())
            .await
            .expect("timed out waiting for a message")
            .expect("connection closed while waiting for a message");
        serde_json::from_str(&line).expect("message should be valid JSON")
    }

    /// Receives a message if one arrives within the wait.
    pub(crate) async fn try_recv(&mut self, wait: Duration) -> Option<Value> {
        match timeout(wait, self.recv_line()).await {
            Ok(Ok(line)) => Some(serde_json::from_str(&line).expect("valid JSON message")),
            Ok(Err(_)) | Err(_) => None,
        }
    }

    async fn recv_line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        let read = self
            .reader
            .read_line(&mut line)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            return Err("eof".to_string());
        }
        Ok(line)
    }

    /// Closes the client write half and waits for the server to finish.
    pub(crate) async fn finish(mut self) -> Result<(), String> {
        let _ = self.write.shutdown().await;
        timeout(Duration::from_secs(2), self.server)
            .await
            .expect("server timed out")
            .expect("server task panicked")
    }
}

/// Builds metadata for one modern request.
pub(crate) fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": PROTOCOL_VERSION_MODERN,
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": { "name": "test-client", "version": "1.0" }
    })
}

/// Builds a legacy initialize request.
pub(crate) fn initialize_request(id: u64, version: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": version,
            "capabilities": {},
            "clientInfo": { "name": "test-client", "version": "1.0" }
        }
    })
}

/// Builds a tools/call request with optional extra params fields.
pub(crate) fn call_request(id: u64, name: &str, arguments: Value, meta: Option<Value>) -> Value {
    let mut params = json!({ "name": name, "arguments": arguments });
    if let Some(meta) = meta {
        params["_meta"] = meta;
    }
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params })
}
