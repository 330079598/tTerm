//! Test double for `McpBackend`, compiled only for the crate's tests.

mod handoff;
mod jobs;
mod session_logs;
mod session_write;
mod sftp;
mod snippets;
mod sudo;
pub(crate) mod support;
mod tunnels;

use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use tterm_core::mcp::host_view::{allowed_tools, filter_hosts};
use tterm_core::mcp::{CapabilityToggles, McpAccessLevel};
use tterm_core::remote_exec::jobs::{JobPoll, JobPollRequest, JobSnapshot, JobStartRequest};
use tterm_core::remote_exec::{ExecOutcome, ExecRequest};

use self::handoff::HandoffState;
use self::jobs::FakeJobs;
use self::session_logs::SessionLogFakeState;
use self::session_write::SessionWriteState;
use self::sftp::SftpFakeState;
use self::snippets::SnippetState;
use self::sudo::SudoPolicyState;
use self::support::{check_cancelled, default_outcome, handle_run_command, lock, narrowing_allows};
use super::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ProgressReporter, ToolCallContext,
    ToolsContext,
};
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use crate::tools::handoff::{
    FocusSessionRequest, FocusSessionResult, OpenMonitorRequest, OpenMonitorResult,
    OpenSessionRequest, OpenSessionResult, OpenSftpPathRequest, OpenSftpPathResult,
    StageCommandRequest, StageCommandResult,
};
use crate::tools::hosts::{
    GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult, duplicate_host_message,
    unavailable_host_message,
};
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

/// A configurable in-memory backend for protocol, server and tool tests.
#[derive(Clone)]
pub struct FakeBackend {
    inner: Arc<FakeInner>,
}

struct FakeInner {
    state: Mutex<FakeState>,
    active_run_commands: AtomicUsize,
    max_active_run_commands: AtomicUsize,
    started_run_commands: AtomicUsize,
    cancelled_run_commands: AtomicUsize,
    release: watch::Sender<bool>,
}

struct FakeState {
    hosts: Vec<HostDetail>,
    capabilities: CapabilityToggles,
    authorization: Authorization,
    host_authorizations: std::collections::HashMap<String, Authorization>,
    hold_run_command: bool,
    exec_outcome: Option<ExecOutcome>,
    exec_error: Option<String>,
    sessions: Vec<SessionSummary>,
    session_text: Option<SessionText>,
    screen_versions: std::collections::HashMap<String, u64>,
    tunnels: Vec<TunnelSummary>,
    context: CurrentContext,
    metrics: HostMetrics,
    sftp: SftpFakeState,
    handoff: HandoffState,
    session_write: SessionWriteState,
    session_logs: SessionLogFakeState,
    jobs: FakeJobs,
    snippets: SnippetState,
    sudo_policy: SudoPolicyState,
    authorize_calls: Vec<ToolCallContext>,
    run_command_requests: Vec<ExecRequest>,
    closed_connections: Vec<String>,
    audit_records: Vec<tterm_core::mcp::audit::AuditRecordInput>,
}

impl Default for FakeState {
    fn default() -> Self {
        Self {
            hosts: Vec::new(),
            capabilities: CapabilityToggles::default(),
            authorization: Authorization::Allow { approved: false },
            host_authorizations: std::collections::HashMap::new(),
            hold_run_command: false,
            exec_outcome: None,
            exec_error: None,
            sessions: Vec::new(),
            session_text: None,
            screen_versions: Default::default(),
            tunnels: Vec::new(),
            context: CurrentContext::default(),
            metrics: HostMetrics::default(),
            sftp: SftpFakeState::default(),
            handoff: HandoffState::default(),
            session_write: SessionWriteState::default(),
            session_logs: SessionLogFakeState::default(),
            jobs: FakeJobs::default(),
            snippets: SnippetState::default(),
            sudo_policy: SudoPolicyState::default(),
            authorize_calls: Vec::new(),
            run_command_requests: Vec::new(),
            closed_connections: Vec::new(),
            audit_records: Vec::new(),
        }
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    /// Creates a backend with all capabilities on, no hosts and allow policy.
    pub fn new() -> Self {
        let (release, _receiver) = watch::channel(false);
        Self {
            inner: Arc::new(FakeInner {
                state: Mutex::new(FakeState::default()),
                active_run_commands: AtomicUsize::new(0),
                max_active_run_commands: AtomicUsize::new(0),
                started_run_commands: AtomicUsize::new(0),
                cancelled_run_commands: AtomicUsize::new(0),
                release,
            }),
        }
    }

    /// Adds a granted host built from its outward summary.
    pub fn add_host(&self, summary: tterm_core::mcp::host_view::HostSummary) {
        self.add_host_detail(HostDetail {
            summary,
            last_connected_at: None,
            monitoring_available: true,
        });
    }

    /// Adds a granted host with full detail fields.
    pub fn add_host_detail(&self, detail: HostDetail) {
        lock(&self.inner.state).hosts.push(detail);
    }

    /// Replaces the reported capability-domain toggles.
    pub fn set_capabilities(&self, capabilities: CapabilityToggles) {
        lock(&self.inner.state).capabilities = capabilities;
    }

    /// Replaces the authorization answer returned by `authorize`.
    pub fn set_authorization(&self, authorization: Authorization) {
        lock(&self.inner.state).authorization = authorization;
    }

    /// Makes `run_command` wait until release or cancellation.
    pub fn set_hold_run_command(&self, hold: bool) {
        self.inner.release.send_replace(false);
        lock(&self.inner.state).hold_run_command = hold;
    }

    /// Releases all currently held and future `run_command` calls.
    pub fn release_run_commands(&self) {
        self.inner.release.send_replace(true);
    }

    /// How many `run_command` calls have started.
    pub fn started_run_commands(&self) -> usize {
        self.inner.started_run_commands.load(Ordering::SeqCst)
    }

    /// The largest number of `run_command` calls active at once.
    pub fn max_active_run_commands(&self) -> usize {
        self.inner.max_active_run_commands.load(Ordering::SeqCst)
    }

    /// How many `run_command` calls observed cancellation.
    pub fn cancelled_run_commands(&self) -> usize {
        self.inner.cancelled_run_commands.load(Ordering::SeqCst)
    }

    /// The authorization contexts recorded so far.
    pub fn authorize_calls(&self) -> Vec<ToolCallContext> {
        lock(&self.inner.state).authorize_calls.clone()
    }

    /// The `run_command` requests recorded so far.
    pub fn run_command_requests(&self) -> Vec<ExecRequest> {
        lock(&self.inner.state).run_command_requests.clone()
    }

    /// The connection ids reported through `connection_closed` so far.
    pub fn closed_connections(&self) -> Vec<String> {
        lock(&self.inner.state).closed_connections.clone()
    }

    /// The audit records reported through `record_audit` so far.
    pub fn audit_records(&self) -> Vec<tterm_core::mcp::audit::AuditRecordInput> {
        lock(&self.inner.state).audit_records.clone()
    }

    /// Sets the returned `run_command` outcome.
    pub fn set_exec_outcome(&self, outcome: ExecOutcome) {
        lock(&self.inner.state).exec_outcome = Some(outcome);
    }

    /// Makes `run_command` fail with the given error.
    pub fn set_exec_error(&self, error: Option<String>) {
        lock(&self.inner.state).exec_error = error;
    }

    /// Sets the sessions returned by `list_sessions`.
    pub fn set_sessions(&self, sessions: Vec<SessionSummary>) {
        lock(&self.inner.state).sessions = sessions;
    }

    /// Sets the text returned by `read_session`.
    pub fn set_session_text(&self, text: SessionText) {
        let mut state = lock(&self.inner.state);
        *state
            .screen_versions
            .entry(text.session_id.clone())
            .or_default() += 1;
        state.session_text = Some(text);
    }

    /// Sets the tunnels returned by `list_tunnels`.
    pub fn set_tunnels(&self, tunnels: Vec<TunnelSummary>) {
        lock(&self.inner.state).tunnels = tunnels;
    }

    /// Sets the context returned by `current_context`.
    pub fn set_current_context(&self, context: CurrentContext) {
        lock(&self.inner.state).context = context;
    }

    /// Sets the metrics returned by `host_metrics`.
    pub fn set_metrics(&self, metrics: HostMetrics) {
        lock(&self.inner.state).metrics = metrics;
    }

    fn visible_hosts(&self, connection: &ConnectionInfo) -> Vec<HostDetail> {
        lock(&self.inner.state)
            .hosts
            .iter()
            .filter(|host| host.summary.access != McpAccessLevel::Hidden)
            .filter(|host| narrowing_allows(host, connection))
            .cloned()
            .collect()
    }
}

#[async_trait]
impl McpBackend for FakeBackend {
    async fn list_tools_context(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<ToolsContext, String> {
        let capabilities = lock(&self.inner.state).capabilities;
        let local_transfers_enabled = lock(&self.inner.state).sftp.local_transfers_enabled;
        let mut allowed_host_tools: Vec<String> = Vec::new();
        for host in self.visible_hosts(connection) {
            for tool in allowed_tools(host.summary.access, &capabilities) {
                if !allowed_host_tools.contains(&tool) {
                    allowed_host_tools.push(tool);
                }
            }
        }
        Ok(ToolsContext {
            capabilities,
            allowed_host_tools,
            local_transfers_enabled,
        })
    }

    async fn check_access(
        &self,
        call: &ToolCallContext,
        _phase: super::AccessPhase,
    ) -> Result<Option<super::AccessScope>, String> {
        let tools = self.list_tools_context(&call.connection).await?;
        if !tools.capabilities.allows_tool(&call.tool_name) {
            return Err("This MCP capability is turned off in the AI access settings.".into());
        }
        Ok(None)
    }

    async fn authorize(
        &self,
        call: &ToolCallContext,
        _cancel: &CancelToken,
    ) -> Result<Authorization, String> {
        let mut state = lock(&self.inner.state);
        state.authorize_calls.push(call.clone());
        state.session_write.apply_pending_nonce_change();
        if let Some(decision) = sudo::authorize_sudo_call(&mut state, call) {
            return Ok(decision);
        }
        if !state.capabilities.allows_tool(&call.tool_name) {
            return Ok(Authorization::Deny(
                "This MCP capability is turned off in the AI access settings.".to_string(),
            ));
        }
        if let Some(host_id) = &call.host_id
            && let Some(decision) = state.host_authorizations.get(host_id)
        {
            return Ok(decision.clone());
        }
        if jobs::fake_job_tool(&call.tool_name) {
            match &state.authorization {
                Authorization::NeedsConfirm(_) | Authorization::TimedOut(_) => {
                    return Ok(Authorization::Allow { approved: false });
                }
                _ => {}
            }
        }
        Ok(state.authorization.clone())
    }

    fn connection_closed(&self, connection_id: &str) {
        self.handle_jobs_connection_closed(connection_id);
        lock(&self.inner.state)
            .closed_connections
            .push(connection_id.to_string());
    }

    async fn record_audit(&self, record: tterm_core::mcp::audit::AuditRecordInput) {
        lock(&self.inner.state).audit_records.push(record);
    }

    async fn list_hosts(
        &self,
        request: ListHostsRequest,
        connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String> {
        let hosts: Vec<_> = self
            .visible_hosts(connection)
            .into_iter()
            .map(|detail| detail.summary)
            .collect();
        let filtered = filter_hosts(&hosts, request.query.as_deref(), request.group.as_deref());
        let start = match request.cursor.as_deref() {
            None => 0,
            Some(cursor) => cursor
                .parse::<usize>()
                .map_err(|_| "The cursor is not valid.".to_string())?,
        };
        let start = start.min(filtered.len());
        let limit = request.limit as usize;
        let page: Vec<_> = filtered.iter().skip(start).take(limit).cloned().collect();
        let next = start + page.len();
        let next_cursor = if next < filtered.len() {
            Some(next.to_string())
        } else {
            None
        };
        Ok(ListHostsResult {
            hosts: page,
            next_cursor,
        })
    }

    async fn get_host(
        &self,
        request: GetHostRequest,
        connection: &ConnectionInfo,
    ) -> Result<HostDetail, String> {
        let mut selector = request.host;
        let hosts = self.visible_hosts(connection);
        if selector == "current" {
            let tab_id = connection
                .tab_context
                .as_ref()
                .map(|context| context.tab_id.clone());
            let host_id = tab_id.and_then(|tab_id| {
                lock(&self.inner.state)
                    .sessions
                    .iter()
                    .find(|session| session.id == tab_id)
                    .and_then(|session| session.host_id.clone())
            });
            match host_id {
                Some(host_id) => selector = host_id,
                None => {
                    return Err(
                        "The current tab is not connected to a saved host. Use list_hosts to see the granted hosts."
                            .to_string(),
                    );
                }
            }
        }
        if let Some(host) = hosts.iter().find(|host| host.summary.id == selector) {
            return Ok(host.clone());
        }
        let matches: Vec<HostDetail> = hosts
            .into_iter()
            .filter(|host| host.summary.name == selector)
            .collect();
        match matches.len() {
            0 => Err(unavailable_host_message(&selector)),
            1 => matches
                .into_iter()
                .next()
                .ok_or_else(|| unavailable_host_message(&selector)),
            _ => Err(duplicate_host_message(&selector, &matches)),
        }
    }

    async fn run_command(
        &self,
        request: ExecRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        handle_run_command(self, request, cancel).await
    }

    async fn list_snippets(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SnippetRecord>, String> {
        Ok(self.handle_list_snippets(connection))
    }

    async fn run_snippet(
        &self,
        request: SnippetExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        self.handle_run_snippet(request, cancel, connection).await
    }

    async fn run_command_with_progress(
        &self,
        request: ExecRequest,
        cancel: CancelToken,
        progress: ProgressReporter,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        if progress.is_enabled() {
            progress.report(1.0, None, Some("Running command".to_string()));
        }
        self.run_command(request, cancel, connection).await
    }

    async fn job_host(&self, job_id: &str, connection: &ConnectionInfo) -> Result<HostRef, String> {
        self.handle_job_host(job_id, connection)
    }

    async fn start_job(
        &self,
        request: JobStartRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<String, String> {
        self.handle_start_job(request, cancel, connection)
    }

    async fn get_job(
        &self,
        request: JobPollRequest,
        connection: &ConnectionInfo,
    ) -> Result<JobPoll, String> {
        self.handle_get_job(request, connection)
    }

    async fn cancel_job(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<JobSnapshot, String> {
        self.handle_cancel_job(job_id, connection)
    }

    async fn read_session_host(
        &self,
        request: &ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        let sessions = lock(&self.inner.state).sessions.clone();
        let id = if request.session == "current" {
            connection.tab_context.as_ref()?.tab_id.clone()
        } else {
            request.session.clone()
        };
        let session = sessions.iter().find(|session| session.id == id)?;
        if session.kind != "ssh" {
            return None;
        }
        let host_id = session.host_id.clone()?;
        let name = self
            .visible_hosts(connection)
            .into_iter()
            .find(|host| host.summary.id == host_id)
            .map(|host| host.summary.name)
            .unwrap_or_else(|| host_id.clone());
        Some(HostRef { id: host_id, name })
    }

    async fn session_host(&self, session: &str, connection: &ConnectionInfo) -> Option<HostRef> {
        self.handle_session_host(session, connection)
    }

    async fn open_session(
        &self,
        request: OpenSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenSessionResult, String> {
        self.handle_open_session(request)
    }

    async fn stage_command(
        &self,
        request: StageCommandRequest,
        connection: &ConnectionInfo,
    ) -> Result<StageCommandResult, String> {
        self.handle_stage_command(request, connection)
    }

    async fn open_sftp_path(
        &self,
        request: OpenSftpPathRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenSftpPathResult, String> {
        self.handle_open_sftp_path(request)
    }

    async fn focus_session(
        &self,
        request: FocusSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<FocusSessionResult, String> {
        self.handle_focus_session(request, connection)
    }

    async fn open_monitor(
        &self,
        request: OpenMonitorRequest,
        _connection: &ConnectionInfo,
    ) -> Result<OpenMonitorResult, String> {
        self.handle_open_monitor(request)
    }

    async fn prepare_send_to_session(
        &self,
        session: &str,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionPrepareResult, String> {
        self.handle_prepare_send_to_session(session, connection)
    }

    async fn send_to_session(
        &self,
        request: SendToSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionResult, String> {
        self.handle_send_to_session(request, connection)
    }

    async fn list_sessions(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        Ok(lock(&self.inner.state).sessions.clone())
    }

    async fn screen_probes(
        &self,
        sessions: &[&str],
        _: &ConnectionInfo,
    ) -> Result<Vec<super::ScreenProbe>, String> {
        support::screen_probes(self, sessions)
    }

    async fn read_session(
        &self,
        request: ReadSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<SessionText, String> {
        if let Some(text) = lock(&self.inner.state).session_text.clone() {
            return Ok(text);
        }
        Ok(SessionText {
            session_id: request.session,
            mode: request.mode,
            fell_back_to_screen: false,
            text: "session output".to_string(),
        })
    }

    async fn search_session_logs(
        &self,
        request: SearchSessionLogsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SearchSessionLogsResult, String> {
        self.handle_search_session_logs(request, cancel, connection)
    }

    async fn sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        self.handle_sftp_list(request, cancel)
    }

    async fn sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        self.handle_sftp_stat(request, cancel)
    }

    async fn sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        self.handle_sftp_read(request, cancel)
    }

    async fn sftp_prepare_write(
        &self,
        request: SftpPrepareWriteRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpPrepareWriteResult, String> {
        self.handle_sftp_prepare_write(request, cancel)
    }

    async fn sftp_write(
        &self,
        request: SftpWriteRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpWriteResult, String> {
        self.handle_sftp_write(request, cancel)
    }

    async fn sftp_mkdir(
        &self,
        request: SftpMkdirRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpMkdirResult, String> {
        self.handle_sftp_mkdir(request, cancel)
    }

    async fn sftp_remove(
        &self,
        request: SftpRemoveRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpRemoveResult, String> {
        self.handle_sftp_remove(request, cancel)
    }

    async fn sftp_rename(
        &self,
        request: SftpRenameRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpRenameResult, String> {
        self.handle_sftp_rename(request, cancel)
    }

    async fn sftp_prepare_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpDownloadPrepareResult, String> {
        self.handle_sftp_prepare_download(request, cancel)
    }

    async fn sftp_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpDownloadResult, String> {
        self.handle_sftp_download(request, cancel)
    }

    async fn sftp_prepare_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpUploadPrepareResult, String> {
        self.handle_sftp_prepare_upload(request, cancel)
    }

    async fn sftp_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpUploadResult, String> {
        self.handle_sftp_upload(request, cancel)
    }

    async fn host_metrics(
        &self,
        _request: HostMetricsRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String> {
        check_cancelled(&cancel)?;
        Ok(lock(&self.inner.state).metrics.clone())
    }

    async fn list_tunnels(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<TunnelSummary>, String> {
        Ok(lock(&self.inner.state).tunnels.clone())
    }

    async fn resolve_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        self.handle_resolve_tunnel(request, connection)
    }

    async fn start_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        check_cancelled(&cancel)?;
        self.handle_start_tunnel(request, connection)
    }

    async fn stop_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        check_cancelled(&cancel)?;
        self.handle_stop_tunnel(request, connection)
    }

    async fn current_context(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<CurrentContext, String> {
        Ok(lock(&self.inner.state).context.clone())
    }
}
