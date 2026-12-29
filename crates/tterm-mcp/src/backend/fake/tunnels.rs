//! Tunnel resolution and start/stop behavior for `FakeBackend`.

use tterm_core::mcp::host_view::HostSummary;

use super::{FakeBackend, lock};
use crate::backend::ConnectionInfo;
use crate::tools::HostRef;
use crate::tools::tunnels::{TunnelRequest, TunnelRuleView, TunnelSummary, TunnelTarget};

const NOT_FOUND: &str = "Tunnel not found";

impl FakeBackend {
    fn visible_tunnel_target(
        &self,
        request: &TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        let summary = lock(&self.inner.state)
            .tunnels
            .iter()
            .find(|tunnel| tunnel.id == request.id)
            .cloned()
            .ok_or_else(|| NOT_FOUND.to_string())?;
        let host_id = summary
            .host_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| NOT_FOUND.to_string())?
            .to_string();
        let host: HostSummary = self
            .visible_hosts(connection)
            .into_iter()
            .find(|host| host.summary.id == host_id)
            .map(|host| host.summary)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        let dynamic = summary.kind == "dynamic";
        Ok(TunnelTarget {
            tunnel: TunnelRuleView {
                id: summary.id,
                name: summary.name,
                kind: summary.kind,
                bind_address: summary.bind_address.unwrap_or_default(),
                bind_port: summary.bind_port.unwrap_or(0),
                target_host: (!dynamic).then_some(summary.target_host).flatten(),
                target_port: (!dynamic).then_some(summary.target_port).flatten(),
                host_id,
            },
            host: HostRef {
                id: host.id,
                name: host.name,
            },
        })
    }

    pub(super) fn handle_resolve_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        self.visible_tunnel_target(&request, connection)
    }

    pub(super) fn handle_start_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.visible_tunnel_target(&request, connection)?;
        let mut state = lock(&self.inner.state);
        let tunnel = state
            .tunnels
            .iter_mut()
            .find(|tunnel| tunnel.id == request.id)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        tunnel.running = true;
        Ok(tunnel.clone())
    }

    pub(super) fn handle_stop_tunnel(
        &self,
        request: TunnelRequest,
        connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        self.visible_tunnel_target(&request, connection)?;
        let mut state = lock(&self.inner.state);
        let tunnel = state
            .tunnels
            .iter_mut()
            .find(|tunnel| tunnel.id == request.id)
            .ok_or_else(|| NOT_FOUND.to_string())?;
        tunnel.running = false;
        Ok(tunnel.clone())
    }
}
