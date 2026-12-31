//! Shared end-to-end test backend for the standalone bridge and remote transports.
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use tterm_core::mcp::host_view::{HostSummary, allowed_tools, filter_hosts, group_path_matches};
use tterm_core::mcp::policy::{self, REMOTE_CAP};
use tterm_core::mcp::{
    CapabilityToggles, HostGrant, McpAccessLevel, PolicyDecision, PolicyInput, ToolClass,
};
use tterm_core::remote_exec::{ExecOutcome, ExecRequest};
use tterm_mcp::backend::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ProgressReporter, ScreenProbe,
    ToolCallContext, ToolsContext,
};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::hosts::{
    GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult, unavailable_host_message,
};
use tterm_mcp::tools::metrics::{CpuMetrics, HostMetrics, HostMetricsRequest, MemoryMetrics};
use tterm_mcp::tools::sessions::{ReadSessionRequest, SessionSummary, SessionText};
use tterm_mcp::tools::sftp::{
    SftpListRequest as LReq, SftpListResult as LRes, SftpReadRequest as RReq,
    SftpReadResult as RRes, SftpStatRequest as SReq, SftpStatResult as SRes,
};
use tterm_mcp::tools::sftp_write::{
    SftpMkdirRequest as MdReq, SftpMkdirResult as MdRes, SftpPrepareWriteRequest as PWReq,
    SftpPrepareWriteResult as PWRes, SftpRemoveRequest as RmReq, SftpRemoveResult as RmRes,
    SftpRenameRequest as RnReq, SftpRenameResult as RnRes, SftpWriteRequest as WReq,
    SftpWriteResult as WRes,
};
use tterm_mcp::tools::snippets::SnippetRecord;
use tterm_mcp::tools::tunnels::{CurrentContext, TunnelRequest, TunnelSummary, TunnelTarget};
type Res<T> = Result<T, String>;
type Conn = ConnectionInfo;
type Tok = CancelToken;
const SFTP_UNAVAILABLE: &str = "SFTP is not available in the E2E backend.";
/// How the backend answers a local `SessionRead` confirmation request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionReadApproval {
    /// Approve the request.
    Approve,
    /// Deny the request.
    Deny,
}
/// A configurable in-memory backend covering local and remote end-to-end tests.
#[derive(Clone)]
pub struct E2eBackend {
    inner: Arc<E2eState>,
}
struct E2eState {
    hosts: Vec<HostEntry>,
    sessions: Vec<SessionSummary>,
    screens: Mutex<HashMap<String, (String, u64)>>,
    snippets: Vec<SnippetRecord>,
    approval: Mutex<SessionReadApproval>,
    metrics: HostMetrics,
}
struct HostEntry {
    detail: HostDetail,
    grant: HostGrant,
}
impl Default for E2eBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl E2eBackend {
    /// Builds the standard host, session, snippet and metrics fixture.
    pub fn new() -> Self {
        let sessions = vec![SessionSummary {
            id: "tab-1".to_string(),
            title: "web-1 shell".to_string(),
            kind: "ssh".to_string(),
            host_id: Some("web-1".to_string()),
            is_active: true,
            ..SessionSummary::default()
        }];
        let mut screens = HashMap::new();
        screens.insert(
            "tab-1".to_string(),
            ("initial screen output".to_string(), 0),
        );
        let metrics = HostMetrics {
            uptime_secs: Some(4242),
            cpu: CpuMetrics {
                cores: Some(4),
                ..Default::default()
            },
            memory: MemoryMetrics {
                total_bytes: 1024,
                ..Default::default()
            },
            ..Default::default()
        };
        let hosts = vec![
            host_entry("web-1", "prod/web", false, McpAccessLevel::FullyTrusted),
            host_entry("prod-db", "prod/db", true, McpAccessLevel::FullyTrusted),
            host_entry("secret-host", "prod/secret", false, McpAccessLevel::Hidden),
        ];
        let snippets = vec![SnippetRecord {
            id: "snip-1".to_string(),
            name: "uptime".to_string(),
            description: "Show host uptime".to_string(),
            scope_type: "global".to_string(),
            scope_id: None,
            platform: "any".to_string(),
            command_text: "uptime".to_string(),
            tags: vec!["health".to_string()],
            variables: Vec::new(),
        }];
        let state = E2eState {
            hosts,
            sessions,
            screens: Mutex::new(screens),
            snippets,
            approval: Mutex::new(SessionReadApproval::Approve),
            metrics,
        };
        Self {
            inner: Arc::new(state),
        }
    }
    /// Replaces the visible screen text for session subscriptions.
    pub fn set_screen(&self, session_id: &str, text: &str) {
        let mut screens = lock(&self.inner.screens);
        let entry = screens.entry(session_id.to_string()).or_default();
        entry.0 = text.to_string();
        entry.1 += 1;
    }
    /// Sets whether local `SessionRead` confirmations are approved or denied.
    pub fn set_session_read_approval(&self, approval: SessionReadApproval) {
        *lock(&self.inner.approval) = approval;
    }
    fn visible_hosts(&self, connection: &Conn) -> Vec<HostDetail> {
        self.inner
            .hosts
            .iter()
            .filter(|entry| entry.detail.summary.access != McpAccessLevel::Hidden)
            .filter(|entry| !(connection.is_remote && entry.grant.protected))
            .filter(|entry| narrowing_allows(&entry.detail, connection))
            .map(|entry| {
                let mut detail = entry.detail.clone();
                if connection.is_remote && detail.summary.access > REMOTE_CAP {
                    detail.summary.access = REMOTE_CAP;
                    detail.summary.allowed_tools =
                        allowed_tools(detail.summary.access, &CapabilityToggles::default());
                    detail
                        .summary
                        .allowed_tools
                        .retain(|tool| tool != "send_to_session");
                }
                detail
            })
            .collect()
    }
}
fn host_entry(id: &str, group: &str, protected: bool, access: McpAccessLevel) -> HostEntry {
    let effective = if protected {
        access.capped_at(McpAccessLevel::Confirm)
    } else {
        access
    };
    let summary = HostSummary {
        id: id.to_string(),
        name: id.to_string(),
        group_path: Some(group.to_string()),
        address: Some("10.0.0.10".to_string()),
        port: 22,
        username: Some("deploy".to_string()),
        distro: Some("ubuntu".to_string()),
        via_jump_hosts: 0,
        via_proxy: false,
        access: effective,
        allowed_tools: allowed_tools(effective, &CapabilityToggles::default()),
    };
    let detail = HostDetail {
        summary,
        last_connected_at: None,
        monitoring_available: true,
    };
    let grant = HostGrant {
        access,
        protected,
        sudo_allowed: false,
    };
    HostEntry { detail, grant }
}
fn narrowing_allows(host: &HostDetail, connection: &Conn) -> bool {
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
#[async_trait]
impl McpBackend for E2eBackend {
    async fn list_tools_context(&self, connection: &Conn) -> Res<ToolsContext> {
        let capabilities = CapabilityToggles::default();
        let mut allowed_host_tools = Vec::new();
        for host in self.visible_hosts(connection) {
            for tool in host.summary.allowed_tools {
                if !allowed_host_tools.contains(&tool) {
                    allowed_host_tools.push(tool);
                }
            }
        }
        Ok(ToolsContext {
            capabilities,
            allowed_host_tools,
            local_transfers_enabled: false,
        })
    }
    async fn authorize(
        &self,
        call: &ToolCallContext,
        _cancel: &Tok,
    ) -> Result<Authorization, String> {
        let host = call.host_id.as_deref().and_then(|id| {
            self.inner
                .hosts
                .iter()
                .find(|entry| entry.detail.summary.id == id)
        });
        let host_grant = host
            .map(|entry| entry.grant.clone())
            .unwrap_or_else(|| HostGrant::new(McpAccessLevel::FullyTrusted));
        let input = PolicyInput {
            enabled: true,
            host_id: call.host_id.clone(),
            host_group_path: host.and_then(|entry| entry.detail.summary.group_path.clone()),
            is_remote: call.connection.is_remote,
            host_grant,
            tool_class: call.tool_class,
            tool_name: Some(call.tool_name.clone()),
            global_ceiling: McpAccessLevel::FullyTrusted,
            client_narrowing: call.connection.narrowing.clone().unwrap_or_default(),
            capabilities: CapabilityToggles::default(),
            sudo_requested: call.sudo_requested,
            temporary_grants: Vec::new(),
            now_secs: 0,
        };
        match policy::decide(&input) {
            PolicyDecision::Allow => Ok(Authorization::Allow { approved: false }),
            PolicyDecision::Deny(reason) => Ok(Authorization::Deny(reason)),
            PolicyDecision::Confirm(spec) => {
                if call.connection.is_remote {
                    return Ok(Authorization::NeedsConfirm(spec.reason.clone()));
                }
                if call.tool_class == ToolClass::SessionRead {
                    return Ok(match *lock(&self.inner.approval) {
                        SessionReadApproval::Approve => Authorization::Allow { approved: true },
                        SessionReadApproval::Deny => Authorization::Deny(
                            "The user denied the session read request.".to_string(),
                        ),
                    });
                }
                Ok(Authorization::Allow { approved: true })
            }
        }
    }
    async fn read_session_host(
        &self,
        request: &ReadSessionRequest,
        connection: &Conn,
    ) -> Option<HostRef> {
        let id = if request.session == "current" {
            connection.tab_context.as_ref()?.tab_id.clone()
        } else {
            request.session.clone()
        };
        let host_id = self
            .inner
            .sessions
            .iter()
            .find(|session| session.id == id && session.kind == "ssh")
            .and_then(|session| session.host_id.clone())?;
        self.visible_hosts(connection)
            .into_iter()
            .find(|host| host.summary.id == host_id)
            .map(|host| HostRef {
                id: host.summary.id,
                name: host.summary.name,
            })
    }
    async fn list_hosts(
        &self,
        request: ListHostsRequest,
        connection: &Conn,
    ) -> Res<ListHostsResult> {
        let summaries: Vec<HostSummary> = self
            .visible_hosts(connection)
            .into_iter()
            .map(|detail| detail.summary)
            .collect();
        let filtered = filter_hosts(
            &summaries,
            request.query.as_deref(),
            request.group.as_deref(),
        );
        let start = request
            .cursor
            .as_deref()
            .and_then(|cursor| cursor.parse::<usize>().ok())
            .unwrap_or(0)
            .min(filtered.len());
        let limit = request.limit.max(1) as usize;
        let hosts: Vec<HostSummary> = filtered.iter().skip(start).take(limit).cloned().collect();
        let next = start + hosts.len();
        Ok(ListHostsResult {
            hosts,
            next_cursor: (next < filtered.len()).then(|| next.to_string()),
        })
    }
    async fn get_host(&self, request: GetHostRequest, connection: &Conn) -> Res<HostDetail> {
        let hosts = self.visible_hosts(connection);
        if let Some(host) = hosts.iter().find(|host| host.summary.id == request.host) {
            return Ok(host.clone());
        }
        let matches: Vec<&HostDetail> = hosts
            .iter()
            .filter(|host| host.summary.name == request.host)
            .collect();
        match matches.as_slice() {
            [host] => Ok((*host).clone()),
            _ => Err(unavailable_host_message(&request.host)),
        }
    }
    async fn run_command(
        &self,
        request: ExecRequest,
        cancel: Tok,
        connection: &Conn,
    ) -> Res<ExecToolResult> {
        self.run_command_with_progress(request, cancel, ProgressReporter::disabled(), connection)
            .await
    }
    async fn run_command_with_progress(
        &self,
        request: ExecRequest,
        cancel: Tok,
        progress: ProgressReporter,
        _: &Conn,
    ) -> Res<ExecToolResult> {
        if cancel.is_cancelled() {
            return Err("The command was cancelled.".to_string());
        }
        progress.report(1.0, Some(2.0), Some("Starting command".to_string()));
        progress.report(2.0, Some(2.0), Some("Command finished".to_string()));
        let name = self
            .inner
            .hosts
            .iter()
            .find(|entry| entry.detail.summary.id == request.host_id)
            .map(|entry| entry.detail.summary.name.clone())
            .unwrap_or_else(|| request.host_id.clone());
        let outcome = ExecOutcome {
            exit_status: Some(0),
            signal: None,
            timed_out: false,
            stdout: format!("ran {}\n", request.command),
            stderr: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            duration_ms: 5,
        };
        Ok(ExecToolResult::from_outcome(
            HostRef {
                id: request.host_id,
                name,
            },
            outcome,
        ))
    }
    async fn list_snippets(&self, _: &Conn) -> Res<Vec<SnippetRecord>> {
        Ok(self.inner.snippets.clone())
    }
    async fn list_sessions(&self, _: &Conn) -> Res<Vec<SessionSummary>> {
        Ok(self.inner.sessions.clone())
    }
    async fn screen_probes(&self, sessions: &[&str], _: &Conn) -> Res<Vec<ScreenProbe>> {
        Ok(sessions
            .iter()
            .map(|session| {
                let id = session.to_string();
                let inner = Arc::clone(&self.inner);
                ScreenProbe {
                    host_id: None,
                    generation: None,
                    version: Box::new(move || lock(&inner.screens).get(&id).map(|v| v.1)),
                }
            })
            .collect())
    }
    async fn read_session(&self, request: ReadSessionRequest, _: &Conn) -> Res<SessionText> {
        let text = lock(&self.inner.screens)
            .get(&request.session)
            .map(|v| v.0.clone())
            .unwrap_or_else(|| "session output".to_string());
        Ok(SessionText {
            session_id: request.session,
            mode: request.mode,
            fell_back_to_screen: false,
            text,
        })
    }
    async fn sftp_list(&self, _: LReq, _: Tok, _: &Conn) -> Res<LRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_stat(&self, _: SReq, _: Tok, _: &Conn) -> Res<SRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_read(&self, _: RReq, _: Tok, _: &Conn) -> Res<RRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_prepare_write(&self, _: PWReq, _: Tok, _: &Conn) -> Res<PWRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_write(&self, _: WReq, _: Tok, _: &Conn) -> Res<WRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_mkdir(&self, _: MdReq, _: Tok, _: &Conn) -> Res<MdRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_remove(&self, _: RmReq, _: Tok, _: &Conn) -> Res<RmRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn sftp_rename(&self, _: RnReq, _: Tok, _: &Conn) -> Res<RnRes> {
        Err(SFTP_UNAVAILABLE.to_string())
    }
    async fn host_metrics(&self, _: HostMetricsRequest, cancel: Tok, _: &Conn) -> Res<HostMetrics> {
        if cancel.is_cancelled() {
            return Err("The operation was cancelled.".to_string());
        }
        Ok(self.inner.metrics.clone())
    }
    async fn list_tunnels(&self, _: &Conn) -> Res<Vec<TunnelSummary>> {
        Ok(Vec::new())
    }
    async fn resolve_tunnel(&self, _: TunnelRequest, _: &Conn) -> Res<TunnelTarget> {
        Err("Tunnels are not available in the E2E backend.".to_string())
    }
    async fn start_tunnel(&self, _: TunnelRequest, _: Tok, _: &Conn) -> Res<TunnelSummary> {
        Err("Tunnels are not available in the E2E backend.".to_string())
    }
    async fn stop_tunnel(&self, _: TunnelRequest, _: Tok, _: &Conn) -> Res<TunnelSummary> {
        Err("Tunnels are not available in the E2E backend.".to_string())
    }
    async fn current_context(&self, _: &Conn) -> Res<CurrentContext> {
        Ok(CurrentContext::default())
    }
}
