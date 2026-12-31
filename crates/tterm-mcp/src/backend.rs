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
use tterm_core::mcp::{
    CapabilityToggles, ClientNarrowing, SessionWritePreview, SftpTransferPreview, ToolClass,
    WritePreview,
};
use tterm_core::remote_exec::ExecRequest;
use tterm_core::remote_exec::jobs::{JobPoll, JobPollRequest, JobSnapshot, JobStartRequest};

use crate::protocol::messages::Era;
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use crate::tools::handoff::{
    FocusSessionRequest, FocusSessionResult, OpenMonitorRequest, OpenMonitorResult,
    OpenSessionRequest, OpenSessionResult, OpenSftpPathRequest, OpenSftpPathResult,
    StageCommandRequest, StageCommandResult,
};
use crate::tools::hosts::{GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult};
use crate::tools::metrics::{HostMetrics, HostMetricsRequest};
use crate::tools::session_logs::{SearchSessionLogsRequest, SearchSessionLogsResult};
use crate::tools::sessions::{
    ReadSessionRequest, SendToSessionPrepareResult, SendToSessionRequest, SendToSessionResult,
    SessionSummary, SessionText,
};
use crate::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use crate::tools::sftp_transfer::{
    SftpDownloadPrepareResult, SftpDownloadRequest, SftpDownloadResult, SftpUploadPrepareResult,
    SftpUploadRequest, SftpUploadResult,
};
use crate::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};
use crate::tools::snippets::{SnippetExecRequest, SnippetRecord};
use crate::tools::tunnels::{CurrentContext, TunnelRequest, TunnelSummary, TunnelTarget};

/// The caller's tab context carried from a future bridge hello.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabContext {
    /// The tab id from the bridge environment.
    pub tab_id: String,
    /// The session nonce of the tab, when provided.
    pub session_nonce: Option<u64>,
}

/// A weak reference to a terminal model. The counter exposes no terminal text.
pub struct ScreenProbe {
    /// A replacement tab or a reconnect requires a new approval.
    pub generation: Option<u64>,
    /// The host must not change during a subscription.
    pub host_id: Option<String>,
    /// Returns None once the original terminal has gone away.
    pub version: Box<dyn Fn() -> Option<u64> + Send + Sync>,
}

/// Information about the client connection that authorization may read.
///
/// The client name and version are self-reported and are never used as an
/// authorization input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// A unique id assigned when this connection is accepted.
    pub connection_id: String,
    /// Stable only within one authenticated HTTP listener lifetime.
    pub http_job_owner: Option<String>,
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
    /// Whether the connection arrived through the remote HTTP endpoint.
    pub is_remote: bool,
    /// The network peer address of a remote connection, for display only.
    pub remote_addr: Option<String>,
}

impl ConnectionInfo {
    /// Keep authorization and audit connection IDs separate from job ownership.
    pub fn job_owner(&self) -> &str {
        self.http_job_owner
            .as_deref()
            .unwrap_or(&self.connection_id)
    }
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
    /// Whether at least one local directory is allowlisted for SFTP transfers.
    pub local_transfers_enabled: bool,
}

/// Distinguishes an eligibility check from permission to execute.
#[derive(Clone, Copy)]
pub enum AccessPhase {
    /// Confirmation can follow a successful preview.
    Preview,
    /// A silent grant must still be valid if no dialog was accepted.
    Execute { approved: bool },
}

/// The resolved target and policy carried across a preview or a batch queue.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessScope {
    /// The saved target, including username, port and jump hosts.
    pub host: tterm_core::profiles::launch::McpHostRecord,
    /// Includes inherited production and sudo restrictions.
    pub grant: tterm_core::mcp::HostGrant,
    /// The command ceiling when the request was made.
    pub ceiling: tterm_core::mcp::McpAccessLevel,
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
    /// An approval-only file-write preview that is never part of audited arguments.
    pub write_preview: Option<WritePreview>,
    /// An approval-only session-write preview that is never part of audited arguments.
    pub session_preview: Option<SessionWritePreview>,
    /// An approval-only SFTP transfer preview that is never part of audited arguments.
    pub transfer_preview: Option<SftpTransferPreview>,
    /// Whether this call requests elevated sudo execution.
    pub sudo_requested: bool,
    /// The runtime activity call id, when the call is tracked for the UI.
    pub call_id: Option<crate::endpoint::activity::CallId>,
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

    /// Checks policy without prompting. A queued operation may only run if its
    /// approval still applies. A backend without this check cannot prepare
    /// remote previews or queue commands.
    async fn check_access(
        &self,
        _call: &ToolCallContext,
        _phase: AccessPhase,
    ) -> Result<Option<AccessScope>, String> {
        Err("This backend cannot verify delayed operations.".into())
    }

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

    /// Resolves the visible host of a tab before authorizing a handoff.
    async fn session_host(&self, _session: &str, _connection: &ConnectionInfo) -> Option<HostRef> {
        None
    }

    /// Opens a new tab for a granted saved host without typing into it.
    async fn open_session(
        &self,
        _request: OpenSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenSessionResult, String> {
        Err("Opening sessions is not available in this backend.".to_string())
    }

    /// Places a guarded command draft in the composer without running it.
    async fn stage_command(
        &self,
        _request: StageCommandRequest,
        _connection: &ConnectionInfo,
    ) -> Result<StageCommandResult, String> {
        Err("Staging commands is not available in this backend.".to_string())
    }

    /// Opens the user's SFTP drawer at a remote path.
    async fn open_sftp_path(
        &self,
        _request: OpenSftpPathRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenSftpPathResult, String> {
        Err("Opening the SFTP drawer is not available in this backend.".to_string())
    }

    /// Selects a visible tab and brings the window forward.
    async fn focus_session(
        &self,
        _request: FocusSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<FocusSessionResult, String> {
        Err("Focusing sessions is not available in this backend.".to_string())
    }

    /// Shows the server monitor panel for a granted host.
    async fn open_monitor(
        &self,
        _request: OpenMonitorRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenMonitorResult, String> {
        Err("Opening the server monitor is not available in this backend.".to_string())
    }

    /// Resolves a session-write target and its redacted tail before approval.
    async fn prepare_send_to_session(
        &self,
        _session: &str,
        _connection: &ConnectionInfo,
    ) -> Result<SendToSessionPrepareResult, String> {
        Err("Session writes are not available in this backend.".to_string())
    }

    /// Types approved text into one visible SSH tab.
    async fn send_to_session(
        &self,
        _request: SendToSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<SendToSessionResult, String> {
        Err("Session writes are not available in this backend.".to_string())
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

    /// Returns the MCP-enabled snippets visible to this connection.
    async fn list_snippets(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<SnippetRecord>, String> {
        Err("Snippets are not available in this backend.".to_string())
    }

    /// Runs one rendered snippet after re-checking the host, mark and scope.
    async fn run_snippet(
        &self,
        _request: SnippetExecRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        Err("Running snippets is not available in this backend.".to_string())
    }

    /// Resolves the host of a job owned by this connection.
    async fn job_host(
        &self,
        _job_id: &str,
        _connection: &ConnectionInfo,
    ) -> Result<HostRef, String> {
        Err("Background jobs are not available in this backend.".to_string())
    }

    /// Starts one background job on a host.
    async fn start_job(
        &self,
        _request: JobStartRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<String, String> {
        Err("Background jobs are not available in this backend.".to_string())
    }

    /// Reads new output from a background job owned by this connection.
    async fn get_job(
        &self,
        _request: JobPollRequest,
        _connection: &ConnectionInfo,
    ) -> Result<JobPoll, String> {
        Err("Background jobs are not available in this backend.".to_string())
    }

    /// Cancels a background job owned by this connection.
    async fn cancel_job(
        &self,
        _job_id: &str,
        _connection: &ConnectionInfo,
    ) -> Result<JobSnapshot, String> {
        Err("Background jobs are not available in this backend.".to_string())
    }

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

    /// Resolve all requested tabs against one policy snapshot, in request order.
    async fn screen_probes(
        &self,
        _sessions: &[&str],
        _connection: &ConnectionInfo,
    ) -> Result<Vec<ScreenProbe>, String> {
        Err("Screen subscriptions are unavailable.".into())
    }

    /// Searches historical session logs for a query.
    async fn search_session_logs(
        &self,
        _request: SearchSessionLogsRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SearchSessionLogsResult, String> {
        Err("Session log search is not available.".to_string())
    }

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

    /// Inspects a write target and reads its text for the approval preview.
    async fn sftp_prepare_write(
        &self,
        request: SftpPrepareWriteRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpPrepareWriteResult, String>;

    /// Writes one text file through an isolated SFTP connection.
    async fn sftp_write(
        &self,
        request: SftpWriteRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpWriteResult, String>;

    /// Creates one directory through an isolated SFTP connection.
    async fn sftp_mkdir(
        &self,
        request: SftpMkdirRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpMkdirResult, String>;

    /// Removes one file or empty directory through an isolated SFTP connection.
    async fn sftp_remove(
        &self,
        request: SftpRemoveRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpRemoveResult, String>;

    /// Renames or moves one path through an isolated SFTP connection.
    async fn sftp_rename(
        &self,
        request: SftpRenameRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpRenameResult, String>;

    /// Inspects a download source and local destination before approval.
    async fn sftp_prepare_download(
        &self,
        _request: SftpDownloadRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpDownloadPrepareResult, String> {
        Err("SFTP downloads are not available in this backend.".to_string())
    }

    /// Downloads one remote file to an allowlisted local destination.
    async fn sftp_download(
        &self,
        _request: SftpDownloadRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpDownloadResult, String> {
        Err("SFTP downloads are not available in this backend.".to_string())
    }

    /// Inspects a local upload source and remote destination before approval.
    async fn sftp_prepare_upload(
        &self,
        _request: SftpUploadRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpUploadPrepareResult, String> {
        Err("SFTP uploads are not available in this backend.".to_string())
    }

    /// Uploads one local file to a remote destination.
    async fn sftp_upload(
        &self,
        _request: SftpUploadRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpUploadResult, String> {
        Err("SFTP uploads are not available in this backend.".to_string())
    }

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

    /// Resolves one visible saved tunnel rule and the host that owns it.
    async fn resolve_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String>;

    /// Starts one visible saved tunnel rule under the MCP connection policy.
    async fn start_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String>;

    /// Stops one visible saved tunnel rule.
    async fn stop_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String>;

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
