//! The GPUI implementation of `McpBackend`.

mod approval;
mod handoff;
mod jobs;
mod read;
pub(crate) mod session_logs;
mod session_read;
mod session_write;
mod snippets;
mod support;
mod transfer;
mod tunnels;
mod write;

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tterm_core::connection_context::connection;
use tterm_core::events::AppEvent;
use tterm_core::events::mcp::{McpEvent, SessionReadPreview};
use tterm_core::mcp::redact::redact_text;
use tterm_core::mcp::{ApprovalDecision, ConfirmSpec, TemporaryGrant};
use tterm_core::mcp_metrics::McpMetricsService;
use tterm_core::mcp_sftp::McpSftpService;
use tterm_core::prompts::{
    PromptId, PromptKind, PromptOptions, PromptOutcome, PromptReply, PromptRequest,
};
use tterm_core::remote_exec::RemoteExecService;
use tterm_core::remote_exec::jobs::{JobPoll, JobPollRequest, JobSnapshot, JobStartRequest};
use tterm_core::services::AppServices;
use tterm_core::tunnel::manager::TunnelManager;

use tterm_mcp::backend::{
    AccessPhase, AccessScope, Authorization, CancelToken, ConnectionInfo, McpBackend,
    ProgressReporter, ToolCallContext, ToolsContext,
};
use tterm_mcp::endpoint::activity::McpActivity;
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::handoff::{
    FocusSessionRequest, FocusSessionResult, OpenMonitorRequest, OpenMonitorResult,
    OpenSessionRequest, OpenSessionResult, OpenSftpPathRequest, OpenSftpPathResult,
    StageCommandRequest, StageCommandResult,
};
use tterm_mcp::tools::hosts::{GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult};
use tterm_mcp::tools::metrics::{HostMetrics, HostMetricsRequest};
use tterm_mcp::tools::session_logs::{SearchSessionLogsRequest, SearchSessionLogsResult};
use tterm_mcp::tools::sessions::{
    ReadSessionRequest, SendToSessionPrepareResult, SendToSessionRequest, SendToSessionResult,
    SessionSummary, SessionText,
};
use tterm_mcp::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use tterm_mcp::tools::sftp_transfer::{
    SftpDownloadPrepareResult, SftpDownloadRequest, SftpDownloadResult, SftpUploadPrepareResult,
    SftpUploadRequest, SftpUploadResult,
};
use tterm_mcp::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};
use tterm_mcp::tools::snippets::{SnippetExecRequest, SnippetRecord};
use tterm_mcp::tools::tunnels::{CurrentContext, TunnelRequest, TunnelSummary, TunnelTarget};

use super::activity::{ApprovalSlot, ApprovalState, lock_approvals};
use super::auth::{CallAuthorization, authorize_call};
use super::catalog::Catalog;
use super::pump::PumpHandle;
use support::unix_now_secs;

const WINDOW_GONE_MESSAGE: &str = "The tTerm window is not open, so the user cannot approve this operation. Ask the user to open the application and try again.";
const DENIED_MESSAGE: &str = "The user denied this operation in tTerm.";
const TIMEOUT_MESSAGE: &str = "The user did not confirm this operation in tTerm before the approval request timed out. Ask the user to approve it and try again.";
const CANCELLED_MESSAGE: &str = "The call was cancelled before the user could approve it. Retry when the client can wait for the decision.";
const CLOSED_MESSAGE: &str = "The approval request closed before the user answered. Ask the user to try the operation again.";
const ALLOWED_TEMPORARY_DURATIONS: [u64; 2] = [600, 900];

/// The running application's MCP backend.
pub(crate) struct GpuiMcpBackend {
    pub(super) services: Arc<AppServices>,
    pub(super) exec: RemoteExecService,
    pub(super) sftp: McpSftpService,
    pub(super) metrics: McpMetricsService,
    tunnels: Arc<TunnelManager>,
    pump: PumpHandle,
    pub(super) approvals: Arc<Mutex<ApprovalState>>,
    pub(super) activity: Arc<McpActivity>,
    next_approval_id: AtomicU64,
}

impl GpuiMcpBackend {
    /// Builds the backend over the running application's services and activity.
    pub(crate) fn new(
        services: Arc<AppServices>,
        pump: PumpHandle,
        activity: Arc<McpActivity>,
    ) -> Self {
        let connection = connection(services.as_ref());
        let secrets = services.shared.secrets.clone();
        Self {
            exec: RemoteExecService::new(connection.clone(), secrets.clone()),
            sftp: McpSftpService::new(connection.clone(), secrets.clone()),
            metrics: McpMetricsService::new(connection, secrets),
            tunnels: Arc::clone(&services.app.tunnels),
            services,
            pump,
            approvals: Arc::new(Mutex::new(ApprovalState::default())),
            activity,
            next_approval_id: AtomicU64::new(1),
        }
    }

    async fn request_approval(
        &self,
        catalog: &Catalog,
        call: &ToolCallContext,
        spec: ConfirmSpec,
        session_read_preview: Option<SessionReadPreview>,
        cancel: &CancelToken,
    ) -> Authorization {
        if self.pump.is_closed() || self.pump.snapshot().await.is_err() {
            return Authorization::Deny(WINDOW_GONE_MESSAGE.to_string());
        }
        if cancel.is_cancelled() {
            return Authorization::Deny(CANCELLED_MESSAGE.to_string());
        }
        let prompts = Arc::clone(&self.services.shared.prompts);
        let owner = match prompts.register_owner(None) {
            Ok(owner) => owner,
            Err(error) => {
                return Authorization::Deny(format!(
                    "The tTerm approval prompt is unavailable: {error}. Ask the user to restart the application and try again."
                ));
            }
        };
        let sequence = self.next_approval_id.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("mcp-approval-{}-{sequence}", std::process::id());
        let reserved = {
            let mut state = lock_approvals(&self.approvals);
            state.pending.reserve(
                request_id.clone(),
                call.connection.connection_id.clone(),
                owner.clone(),
            )
        };
        if let Err(message) = reserved {
            prompts.cancel_owner(&owner);
            return Authorization::Deny(message);
        }
        let _slot = ApprovalSlot {
            state: Arc::clone(&self.approvals),
            request_id: request_id.clone(),
        };
        let payload = approval::approval_request(
            catalog,
            call,
            &spec,
            request_id.clone(),
            session_read_preview,
        );
        let request = PromptRequest {
            id: PromptId(request_id.clone()),
            kind: PromptKind::McpApproval,
            event: AppEvent::Mcp(McpEvent::ApprovalRequest(Box::new(payload))),
            expired_event: Some(AppEvent::Mcp(McpEvent::ApprovalExpired(request_id.clone()))),
        };
        let timeout_secs = u64::from(catalog.settings.approval_timeout_secs).max(1);
        let wait = match prompts.begin(
            request,
            PromptOptions {
                owner: owner.clone(),
                timeout: Duration::from_secs(timeout_secs),
            },
        ) {
            Ok(wait) => wait,
            Err(error) => {
                prompts.cancel_owner(&owner);
                return Authorization::Deny(format!(
                    "The tTerm approval prompt is unavailable: {error}. Ask the user to try again."
                ));
            }
        };
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                prompts.cancel_owner(&owner);
                return Authorization::Deny(CANCELLED_MESSAGE.to_string());
            }
            result = wait.wait() => result,
        };
        match outcome {
            Ok(PromptOutcome::Answered(PromptReply::McpApproval(decision))) => {
                if decision != ApprovalDecision::Deny {
                    let current = match self.load_catalog().await {
                        Ok(current) => current,
                        Err(error) => return Authorization::Deny(error),
                    };
                    if cancel.is_cancelled() {
                        return Authorization::Deny(CANCELLED_MESSAGE.into());
                    }
                    if let Err(error) = super::auth::validate_approval(catalog, &current, call) {
                        return Authorization::Deny(error);
                    }
                }
                // The grant clock starts when the user answers, not when the dialog opened.
                self.apply_decision(catalog, call, &spec, decision, unix_now_secs())
            }
            Ok(PromptOutcome::Answered(_)) => Authorization::Deny(
                "The approval dialog returned an unexpected answer. Ask the user to try again."
                    .to_string(),
            ),
            Ok(PromptOutcome::TimedOut) => Authorization::TimedOut(TIMEOUT_MESSAGE.to_string()),
            Ok(PromptOutcome::Cancelled) => Authorization::Deny(CANCELLED_MESSAGE.to_string()),
            Ok(PromptOutcome::ReceiverClosed) => Authorization::Deny(CLOSED_MESSAGE.to_string()),
            Err(error) => Authorization::Deny(format!(
                "The tTerm approval dialog failed: {error}. Ask the user to try again."
            )),
        }
    }

    fn apply_decision(
        &self,
        catalog: &Catalog,
        call: &ToolCallContext,
        spec: &ConfirmSpec,
        decision: ApprovalDecision,
        now_secs: u64,
    ) -> Authorization {
        match decision {
            ApprovalDecision::Deny => Authorization::Deny(DENIED_MESSAGE.to_string()),
            ApprovalDecision::AllowOnce => Authorization::Allow { approved: true },
            ApprovalDecision::AllowTemporary { duration_secs } => {
                let eligible = approval::temporary_grant_eligible(spec, call);
                if !eligible {
                    return Authorization::Deny(
                        "Temporary approval is not available for this operation. Allow it once or deny it instead."
                            .to_string(),
                    );
                }
                if !ALLOWED_TEMPORARY_DURATIONS.contains(&duration_secs) {
                    return Authorization::Deny(
                        "That temporary approval duration is not supported. Choose 10 or 15 minutes."
                            .to_string(),
                    );
                }
                let Some(host_id) = call.host_id.clone() else {
                    return Authorization::Deny(
                        "This operation has no host to grant temporary access to. Allow it once or deny it instead."
                            .to_string(),
                    );
                };
                match TemporaryGrant::new(host_id, call.tool_class, now_secs, duration_secs) {
                    Ok(grant) => {
                        let host_name = approval::host_display_name(catalog, call);
                        let scope = match super::auth::access_scope(catalog, &grant.host_id) {
                            Ok(scope) => scope,
                            Err(message) => return Authorization::Deny(message),
                        };
                        self.record_grant(call, host_name, grant, scope);
                        Authorization::Allow { approved: true }
                    }
                    Err(error) => Authorization::Deny(format!(
                        "Temporary approval could not be created: {error}. Allow it once instead."
                    )),
                }
            }
        }
    }
}

#[async_trait]
impl McpBackend for GpuiMcpBackend {
    async fn list_tools_context(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<ToolsContext, String> {
        self.list_tools_context_call(connection).await
    }

    async fn check_access(
        &self,
        call: &ToolCallContext,
        phase: AccessPhase,
    ) -> Result<Option<AccessScope>, String> {
        let catalog = self.load_catalog().await?;
        let now = unix_now_secs();
        let grants = self.active_grants(&catalog, call, now);
        super::auth::check_access(&catalog, call, &grants, now, phase)
    }

    async fn authorize(
        &self,
        call: &ToolCallContext,
        cancel: &CancelToken,
    ) -> Result<Authorization, String> {
        if let Some(call_id) = call.call_id {
            self.activity.set_call_host(call_id, call.host_name.clone());
        }
        let catalog = match self.load_catalog().await {
            Ok(catalog) => catalog,
            Err(error) => {
                return Ok(Authorization::Deny(format!(
                    "MCP cannot read its policy: {error}"
                )));
            }
        };
        let now_secs = unix_now_secs();
        let grants = self.active_grants(&catalog, call, now_secs);
        match authorize_call(&catalog, call, &grants, now_secs) {
            CallAuthorization::Allow => Ok(Authorization::Allow { approved: false }),
            CallAuthorization::Deny(reason) => Ok(Authorization::Deny(reason)),
            CallAuthorization::Confirm(mut spec) => {
                let mut call = call.clone();
                if let Some(preview) = call.write_preview.as_mut() {
                    let secrets = self.secret_values().await;
                    if let Some(previous) = preview.previous_text.as_mut() {
                        *previous = redact_text(previous, &secrets);
                    }
                    preview.new_text = redact_text(&preview.new_text, &secrets);
                    spec.write_preview = Some(preview.clone());
                }
                let session_read_preview = match self.prepare_session_read(&catalog, &call).await {
                    Ok(preview) => preview,
                    Err(error) => return Ok(Authorization::Deny(error)),
                };
                Ok(self
                    .request_approval(&catalog, &call, *spec, session_read_preview, cancel)
                    .await)
            }
        }
    }

    fn connection_closed(&self, connection_id: &str) {
        self.connection_closed_call(connection_id);
    }

    async fn record_audit(&self, record: tterm_core::mcp::audit::AuditRecordInput) {
        self.record_audit_call(record).await;
    }

    async fn read_session_host(
        &self,
        request: &ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        self.handoff_session_host(&request.session, connection)
            .await
    }

    async fn session_host(&self, session: &str, connection: &ConnectionInfo) -> Option<HostRef> {
        self.handoff_session_host(session, connection).await
    }

    async fn open_session(
        &self,
        request: OpenSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenSessionResult, String> {
        self.open_session_handoff(request, connection).await
    }

    async fn stage_command(
        &self,
        request: StageCommandRequest,
        connection: &ConnectionInfo,
    ) -> Result<StageCommandResult, String> {
        self.stage_command_handoff(request, connection).await
    }

    async fn open_sftp_path(
        &self,
        request: OpenSftpPathRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenSftpPathResult, String> {
        self.open_sftp_path_handoff(request, connection).await
    }

    async fn focus_session(
        &self,
        request: FocusSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<FocusSessionResult, String> {
        self.focus_session_handoff(request, connection).await
    }

    async fn open_monitor(
        &self,
        request: OpenMonitorRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenMonitorResult, String> {
        self.open_monitor_handoff(request, connection).await
    }

    async fn prepare_send_to_session(
        &self,
        session: &str,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionPrepareResult, String> {
        self.prepare_send_to_session_write(session, connection)
            .await
    }

    async fn send_to_session(
        &self,
        request: SendToSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionResult, String> {
        self.commit_send_to_session(request, connection).await
    }

    async fn list_hosts(
        &self,
        request: ListHostsRequest,
        connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String> {
        self.list_hosts_call(request, connection).await
    }

    async fn get_host(
        &self,
        request: GetHostRequest,
        connection: &ConnectionInfo,
    ) -> Result<HostDetail, String> {
        self.get_host_call(request, connection).await
    }

    async fn run_command(
        &self,
        request: tterm_core::remote_exec::ExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        self.run_command_call(request, cancel, connection).await
    }

    async fn run_command_with_progress(
        &self,
        request: tterm_core::remote_exec::ExecRequest,
        cancel: CancelToken,
        progress: ProgressReporter,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let _heartbeat =
            read::spawn_progress_heartbeat(progress, read::PROGRESS_HEARTBEAT_INTERVAL);
        self.run_command_call(request, cancel, connection).await
    }

    async fn list_snippets(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SnippetRecord>, String> {
        self.visible_snippets(connection).await
    }

    async fn run_snippet(
        &self,
        request: SnippetExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        self.run_snippet_request(request, cancel, connection).await
    }

    async fn job_host(&self, job_id: &str, connection: &ConnectionInfo) -> Result<HostRef, String> {
        self.job_host_ref(job_id, connection).await
    }

    async fn start_job(
        &self,
        request: JobStartRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<String, String> {
        self.start_job_request(request, cancel, connection).await
    }

    async fn get_job(
        &self,
        request: JobPollRequest,
        connection: &ConnectionInfo,
    ) -> Result<JobPoll, String> {
        self.get_job_poll(&request, connection)
    }

    async fn cancel_job(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<JobSnapshot, String> {
        self.cancel_job_request(job_id, connection).await
    }

    async fn list_sessions(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        self.list_sessions_call(connection).await
    }

    async fn read_session(
        &self,
        request: ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SessionText, String> {
        self.read_session_call(request, connection).await
    }

    async fn screen_probes(
        &self,
        sessions: &[&str],
        connection: &ConnectionInfo,
    ) -> Result<Vec<tterm_mcp::backend::ScreenProbe>, String> {
        let catalog = self.load_catalog().await?;
        if !catalog.settings.enabled || !catalog.settings.capabilities.sessions {
            return Err("MCP session access is disabled.".into());
        }
        let visible = super::sessions::filter_visible_sessions(
            self.pump.snapshot().await?,
            &catalog,
            connection,
        );
        sessions
            .iter()
            .map(|session| {
                let tab = super::sessions::resolve_session(&visible, connection, session)?;
                let model = Arc::downgrade(&tab.model);
                Ok(tterm_mcp::backend::ScreenProbe {
                    generation: tab.session_nonce,
                    host_id: tab.host_id.clone(),
                    version: Box::new(move || {
                        model.upgrade().map(|terminal| terminal.content_version())
                    }),
                })
            })
            .collect()
    }

    async fn search_session_logs(
        &self,
        request: SearchSessionLogsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SearchSessionLogsResult, String> {
        self.search_session_logs_call(request, cancel, connection)
            .await
    }

    async fn sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        self.sftp_list_call(request, cancel, connection).await
    }

    async fn sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        self.sftp_stat_call(request, cancel, connection).await
    }

    async fn sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        self.sftp_read_call(request, cancel, connection).await
    }

    async fn sftp_prepare_write(
        &self,
        request: SftpPrepareWriteRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpPrepareWriteResult, String> {
        self.prepare_sftp_write(request, cancel, connection).await
    }

    async fn sftp_write(
        &self,
        request: SftpWriteRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpWriteResult, String> {
        self.commit_sftp_write(request, cancel, connection).await
    }

    async fn sftp_prepare_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpDownloadPrepareResult, String> {
        self.prepare_sftp_download(request, cancel, connection)
            .await
    }

    async fn sftp_download(
        &self,
        request: SftpDownloadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpDownloadResult, String> {
        self.commit_sftp_download(request, cancel, connection).await
    }

    async fn sftp_prepare_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpUploadPrepareResult, String> {
        self.prepare_sftp_upload(request, cancel, connection).await
    }

    async fn sftp_upload(
        &self,
        request: SftpUploadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpUploadResult, String> {
        self.commit_sftp_upload(request, cancel, connection).await
    }

    async fn sftp_mkdir(
        &self,
        request: SftpMkdirRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpMkdirResult, String> {
        self.create_sftp_directory(request, cancel, connection)
            .await
    }

    async fn sftp_remove(
        &self,
        request: SftpRemoveRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpRemoveResult, String> {
        self.remove_sftp_path(request, cancel, connection).await
    }

    async fn sftp_rename(
        &self,
        request: SftpRenameRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpRenameResult, String> {
        self.rename_sftp_path(request, cancel, connection).await
    }

    async fn host_metrics(
        &self,
        request: HostMetricsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String> {
        self.host_metrics_call(request, cancel, connection).await
    }

    async fn list_tunnels(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<TunnelSummary>, String> {
        self.list_tunnels_call(connection).await
    }

    async fn resolve_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        self.resolve_tunnel_target(request, connection).await
    }

    async fn start_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.start_mcp_tunnel(request, cancel, connection).await
    }

    async fn stop_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.stop_mcp_tunnel(request, cancel, connection).await
    }

    async fn current_context(&self, connection: &ConnectionInfo) -> Result<CurrentContext, String> {
        self.current_context_call(connection).await
    }
}
