//! The GPUI implementation of `McpBackend`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use tterm_core::connection_context::connection;
use tterm_core::core::blocking::run_blocking;
use tterm_core::db;
use tterm_core::events::AppEvent;
use tterm_core::events::mcp::{McpApprovalRequest, McpEvent};
use tterm_core::mcp::redact::redact_text;
use tterm_core::mcp::{ApprovalDecision, ConfirmSpec, TemporaryGrant};
use tterm_core::mcp_metrics::McpMetricsService;
use tterm_core::mcp_sftp::McpSftpService;
use tterm_core::prompts::{
    PromptId, PromptKind, PromptOptions, PromptOutcome, PromptReply, PromptRequest,
};
use tterm_core::remote_exec::{ExecRequest, RemoteExecService};
use tterm_core::services::AppServices;
use tterm_core::ssh::secret_store::types::SecretStoreState;
use tterm_core::tunnel::manager::TunnelManager;
use tterm_core::tunnel::manager::list_tunnels_service;
use tterm_core::tunnel::storage::list_tunnel_traffic;

use tterm_mcp::backend::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ToolCallContext, ToolsContext,
};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::hosts::{
    GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult, unavailable_host_message,
};
use tterm_mcp::tools::metrics::{HostMetrics, HostMetricsRequest};
use tterm_mcp::tools::sessions::{ReadSessionRequest, SessionSummary, SessionText};
use tterm_mcp::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use tterm_mcp::tools::tunnels::{CurrentContext, TunnelSummary};

use super::approval::PendingApprovalQueue;
use super::audit;
use super::auth::{CallAuthorization, authorize_call};
use super::catalog::{
    Catalog, get_host_result, list_hosts_result, load_catalog_blocking, tools_context,
    visible_host_ids, visible_hosts,
};
use super::mapping::{map_metrics, map_sftp_list, map_sftp_read, map_sftp_stat, map_tunnels};
use super::pump::PumpHandle;
use super::sessions::{
    filter_visible_sessions, read_snapshot_text, resolve_session, session_summaries, session_text,
};

const WINDOW_GONE_MESSAGE: &str = "The tTerm window is not open, so the user cannot approve this operation. Ask the user to open the application and try again.";
const DENIED_MESSAGE: &str = "The user denied this operation in tTerm.";
const TIMEOUT_MESSAGE: &str = "The user did not confirm this operation in tTerm before the approval request timed out. Ask the user to approve it and try again.";
const CANCELLED_MESSAGE: &str = "The call was cancelled before the user could approve it. Retry when the client can wait for the decision.";
const CLOSED_MESSAGE: &str = "The approval request closed before the user answered. Ask the user to try the operation again.";
const ALLOWED_TEMPORARY_DURATIONS: [u64; 2] = [600, 900];

#[derive(Default)]
struct ApprovalState {
    pending: PendingApprovalQueue,
    grants: HashMap<String, Vec<TemporaryGrant>>,
}

struct ApprovalSlot {
    state: Arc<Mutex<ApprovalState>>,
    request_id: String,
}

impl Drop for ApprovalSlot {
    fn drop(&mut self) {
        lock_approvals(&self.state).pending.remove(&self.request_id);
    }
}

/// The running application's MCP backend.
pub(crate) struct GpuiMcpBackend {
    services: Arc<AppServices>,
    exec: RemoteExecService,
    sftp: McpSftpService,
    metrics: McpMetricsService,
    tunnels: Arc<TunnelManager>,
    pump: PumpHandle,
    approvals: Arc<Mutex<ApprovalState>>,
    next_approval_id: AtomicU64,
}

impl GpuiMcpBackend {
    /// Builds the backend over the running application's services.
    pub(crate) fn new(services: Arc<AppServices>, pump: PumpHandle) -> Self {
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
            next_approval_id: AtomicU64::new(1),
        }
    }

    fn active_grants(&self, connection_id: &str, now_secs: u64) -> Vec<TemporaryGrant> {
        let mut state = lock_approvals(&self.approvals);
        let grants = state.grants.entry(connection_id.to_string()).or_default();
        grants.retain(|grant| grant.expires_at_secs > now_secs);
        grants.clone()
    }

    async fn request_approval(
        &self,
        catalog: &Catalog,
        call: &ToolCallContext,
        spec: ConfirmSpec,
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
        let payload = approval_request(catalog, call, &spec, request_id.clone());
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
                // The grant clock starts when the user answers, not when the dialog opened.
                self.apply_decision(call, &spec, decision, unix_now_secs())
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
        call: &ToolCallContext,
        spec: &ConfirmSpec,
        decision: ApprovalDecision,
        now_secs: u64,
    ) -> Authorization {
        match decision {
            ApprovalDecision::Deny => Authorization::Deny(DENIED_MESSAGE.to_string()),
            ApprovalDecision::AllowOnce => Authorization::Allow { approved: true },
            ApprovalDecision::AllowTemporary { duration_secs } => {
                let eligible = spec.temporary_grant_eligible
                    && call.host_id.is_some()
                    && call.tool_class.temporary_grant_eligible();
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
                        let mut state = lock_approvals(&self.approvals);
                        state
                            .grants
                            .entry(call.connection.connection_id.clone())
                            .or_default()
                            .push(grant);
                        Authorization::Allow { approved: true }
                    }
                    Err(error) => Authorization::Deny(format!(
                        "Temporary approval could not be created: {error}. Allow it once instead."
                    )),
                }
            }
        }
    }

    async fn load_catalog(&self) -> Result<Catalog, String> {
        let config_dir = self.services.shared.paths.config_dir.clone();
        run_blocking(move || load_catalog_blocking(&config_dir)).await
    }

    async fn secret_values(&self) -> Vec<String> {
        let state = self.services.shared.secrets.clone();
        run_blocking(move || collect_secret_values(&state))
            .await
            .unwrap_or_default()
    }

    async fn redact_text(&self, text: &str) -> String {
        let secrets = self.secret_values().await;
        redact_text(text, &secrets)
    }

    async fn resolve_current_host(&self, connection: &ConnectionInfo) -> Result<String, String> {
        let Some(context) = &connection.tab_context else {
            return Err(
                "This connection did not identify a current tab. Pass a host id or name from list_hosts."
                    .to_string(),
            );
        };
        let snapshots = self.pump.snapshot().await?;
        let snapshot = snapshots
            .iter()
            .find(|snapshot| snapshot.id == context.tab_id)
            .ok_or_else(|| {
                "The current tab is no longer open. Use list_hosts to see the granted hosts."
                    .to_string()
            })?;
        if context
            .session_nonce
            .is_some_and(|nonce| snapshot.session_nonce != Some(nonce))
        {
            return Err(
                "The current tab's session changed since this connection was opened. Run list_hosts again."
                    .to_string(),
            );
        }
        snapshot.host_id.clone().ok_or_else(|| {
            "The current tab is not connected to a saved host. Use list_hosts to see the granted hosts."
                .to_string()
        })
    }
}

fn collect_secret_values(state: &SecretStoreState) -> Result<Vec<String>, String> {
    let keys = state.saved_keys()?;
    let mut values = Vec::new();
    for key in keys {
        // A locked vault returns no password for every key, so redaction is
        // skipped while the text still reaches the agent.
        if let Ok(Some(value)) = state.get_password(&key)
            && !value.is_empty()
        {
            values.push(value);
        }
    }
    Ok(values)
}

fn lock_approvals(state: &Mutex<ApprovalState>) -> MutexGuard<'_, ApprovalState> {
    state.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn approval_request(
    catalog: &Catalog,
    call: &ToolCallContext,
    spec: &ConfirmSpec,
    request_id: String,
) -> McpApprovalRequest {
    let record = call.host_id.as_deref().and_then(|host_id| {
        catalog
            .hosts
            .iter()
            .find(|record| record.summary.id == host_id)
    });
    let host_name = record
        .map(|record| record.summary.name.clone())
        .or_else(|| call.host_name.clone());
    let host_group_path = record.and_then(|record| record.summary.group_path.clone());
    let host_address = record.and_then(|record| record.summary.host.clone());
    let temporary_grant_eligible = spec.temporary_grant_eligible
        && call.host_id.is_some()
        && call.tool_class.temporary_grant_eligible();
    McpApprovalRequest {
        request_id,
        connection_id: call.connection.connection_id.clone(),
        tool_name: call.tool_name.clone(),
        tool_class: call.tool_class,
        host_id: call.host_id.clone(),
        host_name,
        host_group_path,
        host_address,
        protected: spec.protected,
        temporary_grant_eligible,
        arguments: call.arguments.clone(),
        client_name: call.connection.client_name.clone(),
        client_version: call.connection.client_version.clone(),
        parent_name: call.connection.parent_name.clone(),
        reason: spec.reason.clone(),
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[async_trait]
impl McpBackend for GpuiMcpBackend {
    async fn list_tools_context(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<ToolsContext, String> {
        let catalog = self.load_catalog().await?;
        Ok(tools_context(&catalog, connection))
    }

    async fn authorize(
        &self,
        call: &ToolCallContext,
        cancel: &CancelToken,
    ) -> Result<Authorization, String> {
        let catalog = match self.load_catalog().await {
            Ok(catalog) => catalog,
            Err(error) => {
                return Ok(Authorization::Deny(format!(
                    "MCP cannot read its policy: {error}"
                )));
            }
        };
        let now_secs = unix_now_secs();
        let grants = self.active_grants(&call.connection.connection_id, now_secs);
        match authorize_call(&catalog, call, &grants, now_secs) {
            CallAuthorization::Allow => Ok(Authorization::Allow { approved: false }),
            CallAuthorization::Deny(reason) => Ok(Authorization::Deny(reason)),
            CallAuthorization::Confirm(spec) => {
                Ok(self.request_approval(&catalog, call, spec, cancel).await)
            }
        }
    }

    fn connection_closed(&self, connection_id: &str) {
        let owners = {
            let mut state = lock_approvals(&self.approvals);
            state.grants.remove(connection_id);
            state.pending.take_connection(connection_id)
        };
        let prompts = &self.services.shared.prompts;
        for owner in owners {
            prompts.cancel_owner(&owner);
        }
    }

    async fn record_audit(&self, record: tterm_core::mcp::audit::AuditRecordInput) {
        let config_dir = self.services.shared.paths.config_dir.clone();
        let _ = run_blocking(move || {
            audit::store_record(&config_dir, record);
            Ok::<(), String>(())
        })
        .await;
    }

    async fn read_session_host(
        &self,
        request: &ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        let catalog = self.load_catalog().await.ok()?;
        let snapshots = self.pump.snapshot().await.ok()?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        let snapshot = resolve_session(&visible, connection, &request.session)
            .ok()?
            .clone();
        if snapshot.kind != "ssh" {
            return None;
        }
        let host_id = snapshot.host_id?;
        let name = catalog
            .hosts
            .iter()
            .find(|record| record.summary.id == host_id)
            .map(|record| record.summary.name.clone())
            .unwrap_or_else(|| host_id.clone());
        Some(HostRef { id: host_id, name })
    }

    async fn list_hosts(
        &self,
        request: ListHostsRequest,
        connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String> {
        let catalog = self.load_catalog().await?;
        list_hosts_result(&catalog, connection, &request)
    }

    async fn get_host(
        &self,
        request: GetHostRequest,
        connection: &ConnectionInfo,
    ) -> Result<HostDetail, String> {
        let catalog = self.load_catalog().await?;
        let selector = if request.host == "current" {
            self.resolve_current_host(connection).await?
        } else {
            request.host
        };
        get_host_result(&catalog, connection, &selector)
    }

    async fn run_command(
        &self,
        request: ExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let catalog = self.load_catalog().await?;
        let host = visible_hosts(&catalog, connection)
            .into_iter()
            .find(|host| host.id == request.host_id)
            .ok_or_else(|| unavailable_host_message(&request.host_id))?;
        let host_ref = HostRef {
            id: host.id,
            name: host.name,
        };
        let outcome = self.exec.run(request, cancel.watch_receiver()).await?;
        let mut result = ExecToolResult::from_outcome(host_ref, outcome);
        let secrets = self.secret_values().await;
        result.stdout = redact_text(&result.stdout, &secrets);
        result.stderr = redact_text(&result.stderr, &secrets);
        Ok(result)
    }

    async fn list_sessions(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        Ok(session_summaries(&visible))
    }

    async fn read_session(
        &self,
        request: ReadSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SessionText, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        let snapshot = resolve_session(&visible, connection, &request.session)?.clone();
        let mode = request.mode;
        let lines = request.lines;
        let render_snapshot = snapshot.clone();
        let render =
            run_blocking(move || read_snapshot_text(&render_snapshot, mode, lines)).await?;
        let secrets = self.secret_values().await;
        let text = redact_text(&render.text, &secrets);
        Ok(session_text(&snapshot, render, text))
    }

    async fn sftp_list(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .list(
                &request.host_id,
                &request.path,
                request.limit as usize,
                request.show_hidden,
                cancel.watch_receiver(),
            )
            .await?;
        Ok(map_sftp_list(outcome))
    }

    async fn sftp_stat(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .stat(&request.host_id, &request.path, cancel.watch_receiver())
            .await?;
        Ok(map_sftp_stat(outcome))
    }

    async fn sftp_read(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        let _ = self.load_catalog().await?;
        let outcome = self
            .sftp
            .read(
                &request.host_id,
                &request.path,
                request.offset,
                request.max_bytes as usize,
                cancel.watch_receiver(),
            )
            .await?;
        let mut result = map_sftp_read(outcome);
        result.text = self.redact_text(&result.text).await;
        Ok(result)
    }

    async fn host_metrics(
        &self,
        request: HostMetricsRequest,
        cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String> {
        let _ = self.load_catalog().await?;
        let snapshot = self
            .metrics
            .snapshot(&request.host_id, cancel.watch_receiver())
            .await?;
        Ok(map_metrics(snapshot))
    }

    async fn list_tunnels(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<TunnelSummary>, String> {
        let catalog = self.load_catalog().await?;
        let visible = visible_host_ids(&catalog, connection);
        let rules = list_tunnels_service().await?;
        let traffic = run_blocking(|| db::read(list_tunnel_traffic)).await?;
        let statuses = self.tunnels.statuses_for(&rules, &traffic);
        Ok(map_tunnels(&rules, &statuses, &visible))
    }

    async fn current_context(&self, connection: &ConnectionInfo) -> Result<CurrentContext, String> {
        let Some(context) = &connection.tab_context else {
            return Ok(CurrentContext::default());
        };
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let snapshot = snapshots
            .iter()
            .find(|snapshot| snapshot.id == context.tab_id);
        let valid = snapshot.is_some_and(|snapshot| {
            context
                .session_nonce
                .is_none_or(|nonce| snapshot.session_nonce == Some(nonce))
        });
        let Some(snapshot) = snapshot.filter(|_| valid) else {
            return Ok(CurrentContext {
                tab_valid: false,
                tab_id: Some(context.tab_id.clone()),
                host: None,
                working_directory: None,
                session_nonce: context.session_nonce,
            });
        };
        let host = if snapshot.kind == "ssh" {
            snapshot
                .host_id
                .as_deref()
                .and_then(|host_id| {
                    visible_hosts(&catalog, connection)
                        .into_iter()
                        .find(|host| host.id == host_id)
                })
                .map(|host| HostRef {
                    id: host.id,
                    name: host.name,
                })
        } else {
            None
        };
        Ok(CurrentContext {
            tab_valid: true,
            tab_id: Some(snapshot.id.clone()),
            host,
            working_directory: snapshot.working_directory.clone(),
            session_nonce: snapshot.session_nonce.or(context.session_nonce),
        })
    }
}
