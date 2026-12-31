//! The GPUI backend's read-only and basic service methods.
//!
//! These implementations forward to the isolated exec, SFTP and metrics
//! services after loading the catalog on a blocking worker.

use std::time::Duration;

use tterm_core::core::blocking::run_blocking;
use tterm_core::db;
use tterm_core::mcp::grants::resolve_host_grant;
use tterm_core::mcp::redact::redact_text;
use tterm_core::remote_exec::ExecRequest;
use tterm_core::tunnel::manager::list_tunnels_service;
use tterm_core::tunnel::storage::list_tunnel_traffic;
use tterm_mcp::backend::{CancelToken, ConnectionInfo, ProgressReporter};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::hosts::{GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult};
use tterm_mcp::tools::metrics::{HostMetrics, HostMetricsRequest};
use tterm_mcp::tools::sessions::SessionSummary;
use tterm_mcp::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use tterm_mcp::tools::tunnels::{CurrentContext, TunnelSummary};

use super::GpuiMcpBackend;
use crate::mcp::catalog::{Catalog, get_host_result, list_hosts_result, visible_host_ids};
use crate::mcp::mapping::{map_metrics, map_sftp_list, map_sftp_read, map_sftp_stat, map_tunnels};
use crate::mcp::sessions::{filter_visible_sessions, session_summaries};

/// The default interval between progress heartbeats for a running command.
pub(super) const PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);

/// Keeps a progress heartbeat task alive until dropped, then aborts it.
pub(super) struct ProgressHeartbeat {
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for ProgressHeartbeat {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

/// Spawns a task that reports elapsed time while a command is in flight.
///
/// Returns `None` when the reporter is disabled so no task is created.
pub(super) fn spawn_progress_heartbeat(
    progress: ProgressReporter,
    interval: Duration,
) -> Option<ProgressHeartbeat> {
    if !progress.is_enabled() {
        return None;
    }
    let handle = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        // Consume the immediate tick so the first report follows one interval.
        ticker.tick().await;
        let mut elapsed: u64 = 0;
        loop {
            ticker.tick().await;
            elapsed += 1;
            progress.report(
                elapsed as f64,
                None,
                Some(format!("Running command ({elapsed}s)")),
            );
        }
    });
    Some(ProgressHeartbeat { handle })
}

impl GpuiMcpBackend {
    /// Builds the dynamic tool context for one connection.
    pub(super) async fn list_tools_context_call(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<tterm_mcp::backend::ToolsContext, String> {
        let catalog = self.load_catalog().await?;
        Ok(crate::mcp::catalog::tools_context(&catalog, connection))
    }

    /// Lists the hosts visible to one connection.
    pub(super) async fn list_hosts_call(
        &self,
        request: ListHostsRequest,
        connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String> {
        let catalog = self.load_catalog().await?;
        list_hosts_result(&catalog, connection, &request)
    }

    /// Resolves one visible host, including the current-tab selector.
    pub(super) async fn get_host_call(
        &self,
        request: GetHostRequest,
        connection: &ConnectionInfo,
    ) -> Result<HostDetail, String> {
        let catalog = self.load_catalog().await?;
        let selector = if request.host == "current" {
            let snapshots = self.pump.snapshot().await?;
            super::super::context::resolve_current_host(&catalog, &snapshots, connection)?
        } else {
            request.host
        };
        get_host_result(&catalog, connection, &selector)
    }

    /// Runs one command on a visible host and redacts its output.
    pub(super) async fn run_command_call(
        &self,
        mut request: ExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let catalog = self.load_catalog().await?;
        request.policy_max_output_bytes = Some(catalog.settings.limits.max_output_bytes);
        request.max_concurrent_per_host = Some(catalog.settings.limits.max_concurrent_per_host);
        let host = crate::mcp::catalog::require_host_tool(
            &catalog,
            connection,
            &request.host_id,
            tterm_core::mcp::TOOL_RUN_COMMAND,
        )?;
        if request.sudo {
            check_sudo_request(&catalog, connection, &request.host_id)?;
        }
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

    /// Lists the terminal tabs visible to one connection.
    pub(super) async fn list_sessions_call(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        Ok(session_summaries(&visible))
    }

    /// Lists one directory through the isolated SFTP service.
    pub(super) async fn sftp_list_call(
        &self,
        request: SftpListRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        crate::mcp::catalog::require_host_tool(
            &self.load_catalog().await?,
            connection,
            &request.host_id,
            tterm_core::mcp::TOOL_SFTP_LIST,
        )?;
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

    /// Returns metadata for one SFTP path.
    pub(super) async fn sftp_stat_call(
        &self,
        request: SftpStatRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        crate::mcp::catalog::require_host_tool(
            &self.load_catalog().await?,
            connection,
            &request.host_id,
            tterm_core::mcp::TOOL_SFTP_STAT,
        )?;
        let outcome = self
            .sftp
            .stat(&request.host_id, &request.path, cancel.watch_receiver())
            .await?;
        Ok(map_sftp_stat(outcome))
    }

    /// Reads a text file through the isolated SFTP service and redacts it.
    pub(super) async fn sftp_read_call(
        &self,
        request: SftpReadRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        crate::mcp::catalog::require_host_tool(
            &self.load_catalog().await?,
            connection,
            &request.host_id,
            tterm_core::mcp::TOOL_SFTP_READ,
        )?;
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

    /// Reads one host metrics snapshot.
    pub(super) async fn host_metrics_call(
        &self,
        request: HostMetricsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String> {
        crate::mcp::catalog::require_host_tool(
            &self.load_catalog().await?,
            connection,
            &request.host_id,
            tterm_core::mcp::TOOL_HOST_METRICS,
        )?;
        let snapshot = self
            .metrics
            .snapshot(&request.host_id, cancel.watch_receiver())
            .await?;
        Ok(map_metrics(snapshot))
    }

    /// Lists tunnels filtered to the hosts this connection can see.
    pub(super) async fn list_tunnels_call(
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

    /// Builds the current-tab context when the connection supplies one.
    pub(super) async fn current_context_call(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<CurrentContext, String> {
        if connection.tab_context.is_none() {
            return Ok(CurrentContext::default());
        }
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        Ok(super::super::context::current_context(
            &catalog, &snapshots, connection,
        ))
    }
}

/// Re-checks sudo eligibility against the freshly loaded catalog before exec.
///
/// Policy already rejects these calls during authorization; this second check
/// protects the execution path if a call bypasses or outlives that decision.
fn check_sudo_request(
    catalog: &Catalog,
    connection: &ConnectionInfo,
    host_id: &str,
) -> Result<(), String> {
    if connection.is_remote {
        return Err("Remote MCP connections cannot use sudo elevation.".to_string());
    }
    if !catalog.settings.capabilities.sudo {
        return Err(
            "Global MCP sudo elevation is turned off in the AI access settings.".to_string(),
        );
    }
    let record = catalog
        .hosts
        .iter()
        .find(|record| record.summary.id == host_id);
    let grant = resolve_host_grant(
        host_id,
        record.and_then(|record| record.group_id.as_deref()),
        &catalog.groups,
        &catalog.grants,
        catalog.settings.default_access,
    );
    if grant.protected {
        return Err("Protected (production) hosts cannot use MCP sudo elevation.".to_string());
    }
    if !grant.sudo_allowed {
        return Err(
            "Sudo elevation is not enabled for this host. Enable it in the settings or use \
             stage_command so the user can run the command manually."
                .to_string(),
        );
    }
    Ok(())
}
