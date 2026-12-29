//! The GPUI backend's tunnel start/stop methods over the shared tunnel manager.

use tterm_core::app_context;
use tterm_core::core::blocking::run_blocking;
use tterm_core::db;
use tterm_core::tunnel::manager::list_tunnels_service;
use tterm_core::tunnel::mcp::start_tunnel_mcp;
use tterm_core::tunnel::storage::list_tunnel_traffic;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_mcp::backend::{CancelToken, ConnectionInfo};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::tunnels::{TunnelRequest, TunnelRuleView, TunnelSummary, TunnelTarget};

use super::super::catalog::visible_hosts;
use super::super::mapping::{map_tunnel_summary, tunnel_kind};
use super::GpuiMcpBackend;

const NOT_FOUND: &str = "Tunnel not found";

impl GpuiMcpBackend {
    async fn visible_tunnel_target(
        &self,
        id: &str,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        let catalog = self.load_catalog().await?;
        let rule = list_tunnels_service()
            .await?
            .into_iter()
            .find(|rule| rule.id == id)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        let host_id = rule.profile_id.trim();
        if host_id.is_empty() {
            return Err(NOT_FOUND.to_string());
        }
        let host = visible_hosts(&catalog, connection)
            .into_iter()
            .find(|host| host.id == host_id)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        let dynamic = rule.kind == TunnelKind::Dynamic;
        Ok(TunnelTarget {
            tunnel: TunnelRuleView {
                id: rule.id,
                name: rule.name,
                kind: tunnel_kind(rule.kind).to_string(),
                bind_address: rule.bind_host,
                bind_port: rule.bind_port,
                target_host: (!dynamic && !rule.dest_host.trim().is_empty())
                    .then(|| rule.dest_host.clone()),
                target_port: (!dynamic && rule.dest_port != 0).then_some(rule.dest_port),
                host_id: host_id.to_string(),
            },
            host: HostRef {
                id: host.id,
                name: host.name,
            },
        })
    }

    async fn tunnel_summary(&self, id: &str) -> Result<TunnelSummary, String> {
        let rule = list_tunnels_service()
            .await?
            .into_iter()
            .find(|rule| rule.id == id)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        let traffic = run_blocking(|| db::read(list_tunnel_traffic)).await?;
        let statuses = self
            .tunnels
            .statuses_for(std::slice::from_ref::<TunnelRule>(&rule), &traffic);
        Ok(map_tunnel_summary(&rule, statuses.first()))
    }

    pub(super) async fn resolve_tunnel_target(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        self.visible_tunnel_target(&request.id, connection).await
    }

    pub(super) async fn start_mcp_tunnel(
        &self,
        request: TunnelRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.visible_tunnel_target(&request.id, connection).await?;
        let context = app_context::tunnel(&self.services);
        start_tunnel_mcp(
            &context,
            &self.tunnels,
            &request.id,
            cancel.watch_receiver(),
        )
        .await?;
        self.tunnel_summary(&request.id).await
    }

    pub(super) async fn stop_mcp_tunnel(
        &self,
        request: TunnelRequest,
        _cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.visible_tunnel_target(&request.id, connection).await?;
        self.tunnels.stop(&request.id).await;
        self.tunnel_summary(&request.id).await
    }
}
