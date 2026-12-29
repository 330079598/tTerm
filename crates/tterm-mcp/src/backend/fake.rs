//! Test double for `McpBackend`, compiled only for the crate's tests.

use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::watch;
use tterm_core::mcp::host_view::{allowed_tools, filter_hosts, group_path_matches};
use tterm_core::mcp::{CapabilityToggles, McpAccessLevel};
use tterm_core::remote_exec::{ExecOutcome, ExecRequest};

use super::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ProgressReporter, ToolCallContext,
    ToolsContext,
};
use crate::tools::HostRef;
use crate::tools::exec::ExecToolResult;
use crate::tools::hosts::{
    GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult, duplicate_host_message,
    unavailable_host_message,
};
use crate::tools::metrics::{HostMetrics, HostMetricsRequest};
use crate::tools::sessions::{ReadSessionRequest, SessionSummary, SessionText};
use crate::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use crate::tools::tunnels::{CurrentContext, TunnelSummary};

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
    hold_run_command: bool,
    exec_outcome: Option<ExecOutcome>,
    exec_error: Option<String>,
    sessions: Vec<SessionSummary>,
    session_text: Option<SessionText>,
    tunnels: Vec<TunnelSummary>,
    context: CurrentContext,
    metrics: HostMetrics,
    sftp_list: Option<SftpListResult>,
    sftp_stat: Option<SftpStatResult>,
    sftp_read: Option<SftpReadResult>,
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
            hold_run_command: false,
            exec_outcome: None,
            exec_error: None,
            sessions: Vec::new(),
            session_text: None,
            tunnels: Vec::new(),
            context: CurrentContext::default(),
            metrics: HostMetrics::default(),
            sftp_list: None,
            sftp_stat: None,
            sftp_read: None,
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
        lock(&self.inner.state).session_text = Some(text);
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

    /// Sets the directory returned by `sftp_list`.
    pub fn set_sftp_list_result(&self, result: SftpListResult) {
        lock(&self.inner.state).sftp_list = Some(result);
    }

    /// Sets the metadata returned by `sftp_stat`.
    pub fn set_sftp_stat_result(&self, result: SftpStatResult) {
        lock(&self.inner.state).sftp_stat = Some(result);
    }

    /// Sets the file content returned by `sftp_read`.
    pub fn set_sftp_read_result(&self, result: SftpReadResult) {
        lock(&self.inner.state).sftp_read = Some(result);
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

fn narrowing_allows(host: &HostDetail, connection: &ConnectionInfo) -> bool {
    let Some(narrowing) = &connection.narrowing else {
        return true;
    };
    narrowing.groups.is_empty()
        || narrowing
            .groups
            .iter()
            .any(|group| group_path_matches(host.summary.group_path.as_deref(), group))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn default_outcome() -> ExecOutcome {
    ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 1,
    }
}

async fn wait_for_release(receiver: &mut watch::Receiver<bool>) {
    let _ = receiver.wait_for(|released| *released).await;
}

#[async_trait]
impl McpBackend for FakeBackend {
    async fn list_tools_context(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<ToolsContext, String> {
        let capabilities = lock(&self.inner.state).capabilities;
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
        })
    }

    async fn authorize(
        &self,
        call: &ToolCallContext,
        _cancel: &CancelToken,
    ) -> Result<Authorization, String> {
        let mut state = lock(&self.inner.state);
        state.authorize_calls.push(call.clone());
        Ok(state.authorization.clone())
    }

    fn connection_closed(&self, connection_id: &str) {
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
        let hold = {
            let mut state = lock(&self.inner.state);
            state.run_command_requests.push(request.clone());
            state.hold_run_command
        };
        let active = self
            .inner
            .active_run_commands
            .fetch_add(1, Ordering::SeqCst)
            + 1;
        self.inner
            .max_active_run_commands
            .fetch_max(active, Ordering::SeqCst);
        self.inner
            .started_run_commands
            .fetch_add(1, Ordering::SeqCst);
        let mut cancelled = cancel.is_cancelled();
        if hold && !cancelled {
            let mut receiver = self.inner.release.subscribe();
            if !*receiver.borrow() {
                tokio::select! {
                    _ = cancel.cancelled() => { cancelled = true; }
                    _ = wait_for_release(&mut receiver) => {}
                }
            }
        }
        self.inner
            .active_run_commands
            .fetch_sub(1, Ordering::SeqCst);
        if cancelled {
            self.inner
                .cancelled_run_commands
                .fetch_add(1, Ordering::SeqCst);
            return Err("The command was cancelled.".to_string());
        }
        let (outcome, error) = {
            let state = lock(&self.inner.state);
            (state.exec_outcome.clone(), state.exec_error.clone())
        };
        if let Some(error) = error {
            return Err(error);
        }
        let name = lock(&self.inner.state)
            .hosts
            .iter()
            .find(|host| host.summary.id == request.host_id)
            .map(|host| host.summary.name.clone())
            .unwrap_or_else(|| request.host_id.clone());
        Ok(ExecToolResult::from_outcome(
            HostRef {
                id: request.host_id,
                name,
            },
            outcome.unwrap_or_else(default_outcome),
        ))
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

    async fn list_sessions(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        Ok(lock(&self.inner.state).sessions.clone())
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

    async fn sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_list.clone() {
            return Ok(result);
        }
        Ok(SftpListResult {
            path: request.path,
            entries: Vec::new(),
            truncated: false,
        })
    }

    async fn sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_stat.clone() {
            return Ok(result);
        }
        Ok(SftpStatResult {
            path: request.path,
            exists: false,
            kind: None,
            size: None,
            permissions: None,
            modified_at: None,
            symlink_target: None,
        })
    }

    async fn sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        check_cancelled(&cancel)?;
        if let Some(result) = lock(&self.inner.state).sftp_read.clone() {
            return Ok(result);
        }
        Ok(SftpReadResult {
            path: request.path,
            offset: request.offset,
            text: String::new(),
            bytes_read: 0,
            truncated: false,
        })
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

    async fn current_context(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<CurrentContext, String> {
        Ok(lock(&self.inner.state).context.clone())
    }
}

fn check_cancelled(cancel: &CancelToken) -> Result<(), String> {
    if cancel.is_cancelled() {
        return Err("The operation was cancelled.".to_string());
    }
    Ok(())
}

/// Builds a granted host summary for tests.
pub fn test_host(
    id: &str,
    name: &str,
    access: McpAccessLevel,
) -> tterm_core::mcp::host_view::HostSummary {
    let capabilities = CapabilityToggles::default();
    tterm_core::mcp::host_view::HostSummary {
        id: id.to_string(),
        name: name.to_string(),
        group_path: Some("prod/web".to_string()),
        address: Some("10.0.1.21".to_string()),
        port: 22,
        username: Some("deploy".to_string()),
        distro: Some("ubuntu".to_string()),
        via_jump_hosts: 0,
        via_proxy: false,
        access,
        allowed_tools: allowed_tools(access, &capabilities),
    }
}

/// Reads a JSON value without panicking on test timeouts.
pub async fn wait_until<F: Fn() -> bool>(condition: F, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
