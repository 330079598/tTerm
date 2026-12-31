//! Shared connection state, framing and outbound writing.

use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Semaphore, mpsc, watch};
use tterm_core::config::mcp_file::McpLimits;

use crate::backend::{CancelToken, ConnectionInfo, McpBackend, ProgressReporter};
use crate::endpoint::activity::McpActivity;
use crate::endpoint::registry::ClientRegistry;
use crate::protocol::jsonrpc::{self, RequestId};
use crate::protocol::messages::{self, Era};

/// RFC 5424 severity levels accepted by `logging/setLevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    /// Detailed debugging information.
    Debug,
    /// Normal informational messages.
    Info,
    /// Normal but significant conditions.
    Notice,
    /// Warning conditions.
    Warning,
    /// Error conditions.
    Error,
    /// Critical conditions.
    Critical,
    /// Action must be taken immediately.
    Alert,
    /// System is unusable.
    Emergency,
}

impl LogLevel {
    /// Parses a lowercase RFC 5424 level name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "notice" => Some(Self::Notice),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            "critical" => Some(Self::Critical),
            "alert" => Some(Self::Alert),
            "emergency" => Some(Self::Emergency),
            _ => None,
        }
    }

    /// Returns the lowercase RFC 5424 name of this level.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
            Self::Alert => "alert",
            Self::Emergency => "emergency",
        }
    }
}

/// One line read from the input stream.
pub(crate) enum ReadLineOutcome {
    /// A complete line without its trailing newline.
    Line(Vec<u8>),
    /// A line longer than the configured maximum, already drained.
    Oversized,
    /// Clean end of input.
    Eof,
}

/// State shared by the reader loop and spawned request tasks.
pub(crate) struct SharedConnection {
    pub(crate) backend: Arc<dyn McpBackend>,
    pub(crate) limits: McpLimits,
    outbound: mpsc::UnboundedSender<Value>,
    info: Mutex<ConnectionInfo>,
    registry: Option<Arc<ClientRegistry>>,
    pub(crate) activity: Option<Arc<McpActivity>>,
    legacy_initialized: AtomicBool,
    cancels: Mutex<HashMap<RequestId, CancelToken>>,
    subscriptions: Mutex<HashMap<String, watch::Sender<bool>>>,
    min_log_level: Mutex<LogLevel>,
    closed: AtomicBool,
    tool_list: Mutex<Option<Vec<String>>>,
    pub(crate) budget: Arc<CallBudget>,
    pub(crate) tool_changes: watch::Sender<()>,
}

/// One budget per local client or authenticated remote listener.
pub(crate) struct CallBudget {
    rate: Mutex<RateLimiter>,
    pub(crate) calls: Semaphore,
    pub(crate) streams: Arc<Semaphore>,
}

impl CallBudget {
    pub(crate) fn new(limits: &McpLimits) -> Arc<Self> {
        Arc::new(Self {
            rate: Mutex::default(),
            calls: Semaphore::new(limits.max_concurrent_calls_per_client.max(1) as usize),
            streams: Arc::new(Semaphore::new(limits.max_clients.clamp(1, 32) as usize)),
        })
    }
}

impl SharedConnection {
    /// Builds shared state for one connection.
    pub(crate) fn new_with_info(
        backend: Arc<dyn McpBackend>,
        limits: McpLimits,
        outbound: mpsc::UnboundedSender<Value>,
        info: ConnectionInfo,
        registry: Option<Arc<ClientRegistry>>,
        activity: Option<Arc<McpActivity>>,
    ) -> Self {
        let budget = registry
            .as_ref()
            .and_then(|r| r.remote_budget.clone())
            .unwrap_or_else(|| CallBudget::new(&limits));
        let tool_changes = registry
            .as_ref()
            .map(|r| r.tool_changes.clone())
            .unwrap_or_else(|| watch::channel(()).0);
        Self {
            backend,
            limits,
            outbound,
            info: Mutex::new(info),
            registry,
            activity,
            legacy_initialized: AtomicBool::new(false),
            cancels: Mutex::new(HashMap::new()),
            subscriptions: Mutex::new(HashMap::new()),
            min_log_level: Mutex::new(LogLevel::Info),
            closed: AtomicBool::new(false),
            tool_list: Mutex::new(None),
            budget,
            tool_changes,
        }
    }

    /// Queues one outbound JSON-RPC message for the writer task.
    pub(crate) fn send(&self, message: Value) {
        let _ = self.outbound.send(message);
    }

    /// Stop reading requests when the writer can no longer deliver responses.
    pub(crate) async fn writer_closed(&self) {
        self.outbound.closed().await;
    }

    /// Records the minimum severity accepted by `logging/setLevel`.
    pub(crate) fn set_log_level(&self, level: LogLevel) {
        *lock(&self.min_log_level) = level;
    }

    /// Sends a `notifications/message` when the level passes the threshold.
    pub(crate) fn send_log(&self, level: LogLevel, logger: &str, message: &str) {
        if level < *lock(&self.min_log_level) {
            return;
        }
        self.send(jsonrpc::notification_message(
            "notifications/message",
            messages::log_notification_params(level.as_str(), logger, message),
        ));
    }

    /// Stores a session subscription and stops any previous one for the URI.
    pub(crate) fn register_subscription(&self, uri: String, stop: watch::Sender<bool>) {
        let mut subscriptions = lock(&self.subscriptions);
        if self.closed.load(Ordering::SeqCst) {
            stop.send_replace(true);
            return;
        }
        let previous = subscriptions.insert(uri, stop);
        if let Some(previous) = previous {
            previous.send_replace(true);
        }
    }

    /// Removes one subscription and stops its polling task.
    pub(crate) fn unsubscribe(&self, uri: &str) -> bool {
        let removed = lock(&self.subscriptions).remove(uri);
        match removed {
            Some(stop) => {
                stop.send_replace(true);
                true
            }
            None => false,
        }
    }

    /// Removes a subscription only when it is still the task's own entry.
    pub(crate) fn unsubscribe_current(&self, uri: &str, stop: &watch::Sender<bool>) -> bool {
        let removed = {
            let mut subscriptions = lock(&self.subscriptions);
            let current = subscriptions
                .get(uri)
                .is_some_and(|entry| entry.same_channel(stop));
            if current {
                subscriptions.remove(uri)
            } else {
                None
            }
        };
        match removed {
            Some(removed) => {
                removed.send_replace(true);
                true
            }
            None => false,
        }
    }

    /// Returns a snapshot of the connection metadata.
    pub(crate) fn connection_info(&self) -> ConnectionInfo {
        lock(&self.info).clone()
    }

    /// Returns the currently selected protocol era.
    pub(crate) fn current_era(&self) -> Era {
        lock(&self.info).era
    }

    /// Records a successful legacy `initialize` handshake.
    pub(crate) fn set_legacy_connection(
        &self,
        protocol_version: &str,
        client_name: Option<String>,
        client_version: Option<String>,
    ) {
        let identity = {
            let mut info = lock(&self.info);
            info.era = Era::Legacy;
            info.protocol_version = Some(protocol_version.to_string());
            info.client_name = client_name;
            info.client_version = client_version;
            (
                info.connection_id.clone(),
                info.client_name.clone(),
                info.client_version.clone(),
            )
        };
        self.legacy_initialized.store(true, Ordering::SeqCst);
        self.update_registry_identity(identity);
    }

    /// Records a modern request's protocol version and optional client info.
    pub(crate) fn set_modern_connection(
        &self,
        protocol_version: &str,
        client_name: Option<String>,
        client_version: Option<String>,
    ) {
        let identity = {
            let mut info = lock(&self.info);
            info.era = Era::Modern;
            info.protocol_version = Some(protocol_version.to_string());
            if client_name.is_some() {
                info.client_name = client_name;
            }
            if client_version.is_some() {
                info.client_version = client_version;
            }
            (
                info.connection_id.clone(),
                info.client_name.clone(),
                info.client_version.clone(),
            )
        };
        self.update_registry_identity(identity);
    }

    fn update_registry_identity(&self, identity: (String, Option<String>, Option<String>)) {
        let Some(registry) = &self.registry else {
            return;
        };
        registry.set_client_identity(&identity.0, identity.1, identity.2, self.current_era());
    }

    /// Counts one accepted `tools/call` request for this connection.
    pub(crate) fn record_call(&self) {
        let Some(registry) = &self.registry else {
            return;
        };
        let connection_id = lock(&self.info).connection_id.clone();
        registry.record_call(&connection_id);
    }

    /// Whether a legacy handshake completed successfully.
    pub(crate) fn legacy_initialized(&self) -> bool {
        self.legacy_initialized.load(Ordering::SeqCst)
    }

    /// Checks and consumes one call from the per-minute rate window.
    pub(crate) fn try_allow_call(&self) -> bool {
        lock(&self.budget.rate).allow(self.limits.max_calls_per_minute, Instant::now())
    }

    /// Registers an in-flight call's cancellation token.
    pub(crate) fn register_call(&self, id: RequestId) -> Option<CancelToken> {
        let mut calls = lock(&self.cancels);
        if self.closed.load(Ordering::SeqCst) || calls.contains_key(&id) {
            self.send(jsonrpc::error_response(
                Some(&id),
                &jsonrpc::RpcError::invalid_request(
                    "Connection closed or request ID already active.",
                ),
            ));
            return None;
        }
        let token = CancelToken::new();
        calls.insert(id, token.clone());
        Some(token)
    }

    /// Cancels the in-flight call with this id, if its response has not gone
    /// out yet.
    pub(crate) fn cancel_call(&self, id: &RequestId) {
        let token = lock(&self.cancels).get(id).cloned();
        if let Some(token) = token {
            token.cancel();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Close once, even when transport shutdown races a client disconnect.
    pub(crate) fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let tokens: Vec<CancelToken> = lock(&self.cancels).values().cloned().collect();
        for token in tokens {
            token.cancel();
        }
        let subscriptions: Vec<watch::Sender<bool>> = lock(&self.subscriptions)
            .drain()
            .map(|(_, stop)| stop)
            .collect();
        for stop in subscriptions {
            stop.send_replace(true);
        }
        let id = lock(&self.info).connection_id.clone();
        if let Some(registry) = &self.registry {
            registry.unregister(&id);
        }
        self.backend.connection_closed(&id);
        if let Some(activity) = &self.activity {
            activity.clear_grants_for_connection(&id);
        }
    }

    /// Removes a call from the in-flight map and returns whether its response
    /// should still be sent.
    pub(crate) fn complete_call(&self, id: &RequestId, token: &CancelToken) -> bool {
        let mut cancels = lock(&self.cancels);
        cancels.remove(id);
        !token.is_cancelled()
    }

    /// Builds a progress reporter bound to this connection's writer.
    pub(crate) fn progress_reporter(&self, token: Option<Value>) -> ProgressReporter {
        match token {
            Some(token) => {
                let outbound = self.outbound.clone();
                ProgressReporter::new(token, move |params| {
                    let message = jsonrpc::notification_message("notifications/progress", params);
                    let _ = outbound.send(message);
                })
            }
            None => ProgressReporter::disabled(),
        }
    }

    /// Updates the last advertised tool list and emits `list_changed` when it
    /// differs from the previously advertised one.
    pub(crate) fn note_visible_tools(&self, names: Vec<String>) {
        let changed = {
            let mut guard = lock(&self.tool_list);
            let changed = guard.as_ref().is_some_and(|previous| previous != &names);
            *guard = Some(names);
            changed
        };
        if changed && self.current_era() == Era::Legacy && !self.connection_info().is_remote {
            self.send(jsonrpc::notification_message(
                "notifications/tools/list_changed",
                json!({}),
            ));
        }
    }
}

/// Locks a mutex even if a previous holder panicked; the data is plain state.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[derive(Default)]
struct RateLimiter {
    timestamps: VecDeque<Instant>,
}

impl RateLimiter {
    fn allow(&mut self, limit: u32, now: Instant) -> bool {
        let window = Duration::from_secs(60);
        while let Some(front) = self.timestamps.front() {
            match now.checked_duration_since(*front) {
                Some(elapsed) if elapsed >= window => {
                    self.timestamps.pop_front();
                }
                _ => break,
            }
        }
        if limit == 0 || self.timestamps.len() >= limit as usize {
            return false;
        }
        self.timestamps.push_back(now);
        true
    }
}

/// Reads one newline-delimited line while refusing lines longer than `max`.
pub(crate) async fn read_line_limited<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    max: usize,
) -> Result<ReadLineOutcome, String> {
    let mut buffer = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|error| format!("Failed to read MCP input: {error}"))?;
        if available.is_empty() {
            if buffer.is_empty() {
                return Ok(ReadLineOutcome::Eof);
            }
            return Ok(ReadLineOutcome::Line(trim_carriage_return(buffer)));
        }
        if let Some(position) = available.iter().position(|&byte| byte == b'\n') {
            if buffer.len() + position > max {
                reader.consume(position + 1);
                return Ok(ReadLineOutcome::Oversized);
            }
            buffer.extend_from_slice(&available[..position]);
            reader.consume(position + 1);
            return Ok(ReadLineOutcome::Line(trim_carriage_return(buffer)));
        }
        if buffer.len() + available.len() > max {
            let consumed = available.len();
            reader.consume(consumed);
            drain_until_newline(reader).await?;
            return Ok(ReadLineOutcome::Oversized);
        }
        buffer.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }
}

fn trim_carriage_return(mut buffer: Vec<u8>) -> Vec<u8> {
    if buffer.last() == Some(&b'\r') {
        buffer.pop();
    }
    buffer
}

async fn drain_until_newline<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<(), String> {
    loop {
        let next = {
            let available = reader
                .fill_buf()
                .await
                .map_err(|error| format!("Failed to read MCP input: {error}"))?;
            if available.is_empty() {
                None
            } else {
                match available.iter().position(|&byte| byte == b'\n') {
                    Some(position) => Some(Some(position + 1)),
                    None => Some(None),
                }
            }
        };
        match next {
            None => return Ok(()),
            Some(Some(consumed)) => {
                reader.consume(consumed);
                return Ok(());
            }
            Some(None) => {
                let available = reader
                    .fill_buf()
                    .await
                    .map_err(|error| format!("Failed to read MCP input: {error}"))?;
                let consumed = available.len();
                if consumed == 0 {
                    return Ok(());
                }
                reader.consume(consumed);
            }
        }
    }
}

/// Writes outbound messages as newline-delimited compact JSON.
pub(crate) async fn writer_loop<W: AsyncWrite + Unpin>(
    mut writer: W,
    mut receiver: mpsc::UnboundedReceiver<Value>,
) -> Result<(), String> {
    while let Some(message) = receiver.recv().await {
        let line = jsonrpc::serialize_message(&message)?;
        writer
            .write_all(line.as_bytes())
            .await
            .map_err(|error| format!("Failed to write MCP output: {error}"))?;
        writer
            .write_all(b"\n")
            .await
            .map_err(|error| format!("Failed to write MCP output: {error}"))?;
        writer
            .flush()
            .await
            .map_err(|error| format!("Failed to write MCP output: {error}"))?;
    }
    Ok(())
}
