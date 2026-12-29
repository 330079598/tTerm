//! The trait that decouples the MCP server from the running application.
//!
//! The tools layer validates arguments, asks `authorize` for a policy decision
//! and then calls one capability method. Authorization always comes from the
//! host application, never from client-provided names or tool annotations.

#[cfg(test)]
pub(crate) mod fake;

use async_trait::async_trait;
use serde_json::{Map, Value};
use std::sync::Arc;
use tokio::sync::watch;
use tterm_core::mcp::{CapabilityToggles, ClientNarrowing, ToolClass};
use tterm_core::remote_exec::ExecRequest;

use crate::protocol::messages::Era;
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use crate::tools::hosts::{GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult};
use crate::tools::metrics::{HostMetrics, HostMetricsRequest};
use crate::tools::sessions::{ReadSessionRequest, SessionSummary, SessionText};
use crate::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use crate::tools::tunnels::{CurrentContext, TunnelSummary};

/// The caller's tab context carried from a future bridge hello.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabContext {
    /// The tab id from the bridge environment.
    pub tab_id: String,
    /// The session nonce of the tab, when provided.
    pub session_nonce: Option<u64>,
}

/// Information about the client connection that authorization may read.
///
/// The client name and version are self-reported and are never used as an
/// authorization input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// A unique id assigned when this connection is accepted.
    pub connection_id: String,
    /// The self-reported client name.
    pub client_name: Option<String>,
    /// The self-reported client version.
    pub client_version: Option<String>,
    /// The negotiated protocol version, when one has been selected.
    pub protocol_version: Option<String>,
    /// The selected protocol era.
    pub era: Era,
    /// Optional client-side narrowing from the bridge hello.
    pub narrowing: Option<ClientNarrowing>,
    /// Optional tab context from a future bridge hello.
    pub tab_context: Option<TabContext>,
    /// The parent process id observed by the bridge, for display only.
    pub parent_pid: Option<u32>,
    /// The parent process name observed by the bridge, for display only.
    pub parent_name: Option<String>,
}

static NEXT_CONNECTION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Returns a process-unique id for one accepted MCP connection.
pub fn next_connection_id() -> String {
    let sequence = NEXT_CONNECTION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("mcp-{}-{sequence}", std::process::id())
}

/// What the backend reports for dynamic `tools/list` filtering.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolsContext {
    /// The current global capability-domain toggles.
    pub capabilities: CapabilityToggles,
    /// The union of tool names allowed by at least one currently visible host.
    pub allowed_host_tools: Vec<String>,
}

/// The backend's decision for one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authorization {
    /// The call may run; `approved` records whether the approval dialog allowed it.
    Allow { approved: bool },
    /// The call is refused with a message shown to the agent.
    Deny(String),
    /// The call needs approval that this connection cannot obtain.
    NeedsConfirm(String),
    /// The approval dialog timed out with a message shown to the agent.
    TimedOut(String),
}

impl Default for Authorization {
    fn default() -> Self {
        Self::Allow { approved: false }
    }
}

/// Everything the backend needs to authorize one tool call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallContext {
    /// The tool being called.
    pub tool_name: String,
    /// The tool's tTerm authorization class.
    pub tool_class: ToolClass,
    /// The resolved host id, when the tool targets a host.
    pub host_id: Option<String>,
    /// The resolved host name, when the tool targets a host.
    pub host_name: Option<String>,
    /// The validated or raw arguments object.
    pub arguments: Value,
    /// The connection making the call.
    pub connection: ConnectionInfo,
}

/// A small cloneable cancellation token driven by `notifications/cancelled`.
#[derive(Debug, Clone)]
pub struct CancelToken {
    sender: Arc<watch::Sender<bool>>,
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelToken {
    /// Creates an uncancelled token.
    pub fn new() -> Self {
        let (sender, _receiver) = watch::channel(false);
        Self {
            sender: Arc::new(sender),
        }
    }

    /// Marks the token cancelled.
    pub fn cancel(&self) {
        let _ = self.sender.send_replace(true);
    }

    /// Whether the token has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        *self.sender.borrow()
    }

    /// Waits until the token becomes cancelled.
    pub async fn cancelled(&self) {
        let mut receiver = self.sender.subscribe();
        if *receiver.borrow() {
            return;
        }
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }

    /// Returns a watch receiver for code that expects a cancellation channel.
    pub fn watch_receiver(&self) -> watch::Receiver<bool> {
        self.sender.subscribe()
    }
}

/// Emits `notifications/progress` for a call that supplied a progress token.
#[derive(Clone)]
pub struct ProgressReporter {
    inner: Option<Arc<ProgressInner>>,
}

struct ProgressInner {
    token: Value,
    emit: Box<dyn Fn(Value) + Send + Sync>,
}

impl ProgressReporter {
    /// Creates a reporter for a call with an explicit progress token.
    pub fn new(token: Value, emit: impl Fn(Value) + Send + Sync + 'static) -> Self {
        Self {
            inner: Some(Arc::new(ProgressInner {
                token,
                emit: Box::new(emit),
            })),
        }
    }

    /// Creates a reporter that discards progress updates.
    pub fn disabled() -> Self {
        Self { inner: None }
    }

    /// Whether this reporter emits notifications.
    pub fn is_enabled(&self) -> bool {
        self.inner.is_some()
    }

    /// Reports progress to the connection when a token was supplied.
    pub fn report(&self, progress: f64, total: Option<f64>, message: Option<String>) {
        let Some(inner) = &self.inner else {
            return;
        };
        let mut params = Map::new();
        params.insert("progressToken".to_string(), inner.token.clone());
        params.insert(
            "progress".to_string(),
            serde_json::Number::from_f64(progress)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
        if let Some(total) = total
            && let Some(number) = serde_json::Number::from_f64(total)
        {
            params.insert("total".to_string(), Value::Number(number));
        }
        if let Some(message) = message {
            params.insert("message".to_string(), Value::String(message));
        }
        (inner.emit)(Value::Object(params));
    }
}

/// Everything the MCP server needs from the running application.
#[async_trait]
pub trait McpBackend: Send + Sync {
    /// Reports capability toggles and the tools currently visible hosts allow.
    async fn list_tools_context(&self, connection: &ConnectionInfo)
    -> Result<ToolsContext, String>;

    /// Decides whether one tool call may run.
    async fn authorize(
        &self,
        call: &ToolCallContext,
        cancel: &CancelToken,
    ) -> Result<Authorization, String>;

    /// Releases a closed connection's temporary grants and pending approvals.
    fn connection_closed(&self, _connection_id: &str) {}

    /// Records one completed tool call; failures are ignored by the caller.
    async fn record_audit(&self, _record: tterm_core::mcp::audit::AuditRecordInput) {}

    /// Resolves the host of a session read before authorization, when known.
    async fn read_session_host(
        &self,
        _request: &ReadSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        None
    }

    /// Lists granted hosts with optional filtering and pagination.
    async fn list_hosts(
        &self,
        request: ListHostsRequest,
        connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String>;

    /// Resolves one host by id or name and returns its safe detail.
    async fn get_host(
        &self,
        request: GetHostRequest,
        connection: &ConnectionInfo,
    ) -> Result<HostDetail, String>;

    /// Runs one command on a host over a dedicated exec channel.
    async fn run_command(
        &self,
        request: ExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String>;

    /// Lists terminal tabs visible to MCP.
    async fn list_sessions(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String>;

    /// Reads text from one terminal tab.
    async fn read_session(
        &self,
        request: ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SessionText, String>;

    /// Lists a directory through an isolated SFTP connection.
    async fn sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String>;

    /// Returns metadata for one SFTP path.
    async fn sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String>;

    /// Reads a text file through an isolated SFTP connection.
    async fn sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String>;

    /// Collects one metrics snapshot from a host.
    async fn host_metrics(
        &self,
        request: HostMetricsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String>;

    /// Lists saved port-forwarding rules with their state and traffic.
    async fn list_tunnels(&self, connection: &ConnectionInfo)
    -> Result<Vec<TunnelSummary>, String>;

    /// Returns the context of the caller's tab when the bridge carried one.
    async fn current_context(&self, connection: &ConnectionInfo) -> Result<CurrentContext, String>;

    /// Runs one command and reports progress while it is in flight.
    ///
    /// The default delegates to `run_command`; backends that can stream
    /// progress override this to report updates to the supplied reporter.
    async fn run_command_with_progress(
        &self,
        request: ExecRequest,
        cancel: CancelToken,
        progress: ProgressReporter,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let _ = progress;
        self.run_command(request, cancel, connection).await
    }
}
