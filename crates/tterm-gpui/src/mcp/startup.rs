//! Starts the local MCP endpoint for the running GPUI application.

use std::path::PathBuf;
use std::sync::Arc;

use tterm_core::config::mcp_file::McpLimits;
use tterm_core::services::AppServices;
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::activity::McpActivity;
use tterm_mcp::endpoint::http::{HttpEndpointConfig, HttpEndpointServer};
use tterm_mcp::endpoint::{EndpointServer, start_with_activity};

use super::backend::GpuiMcpBackend;
use super::pump::PumpHandle;

/// Builds the GPUI backend and starts the local endpoint listener.
pub(crate) fn start_endpoint(
    identifier: String,
    cache_dir: PathBuf,
    services: Arc<AppServices>,
    pump: PumpHandle,
    limits: McpLimits,
    activity: Arc<McpActivity>,
) -> Result<(EndpointServer, Arc<GpuiMcpBackend>), String> {
    let backend = Arc::new(GpuiMcpBackend::new(services, pump, Arc::clone(&activity)));
    let trait_backend: Arc<dyn McpBackend> = backend.clone();
    let server = start_with_activity(identifier, cache_dir, trait_backend, limits, activity)?;
    Ok((server, backend))
}

/// Validates the remote port and starts the loopback HTTP endpoint listener.
pub(crate) fn start_remote_endpoint(
    port: u16,
    bearer_token: String,
    backend: Arc<dyn McpBackend>,
    limits: McpLimits,
    activity: Arc<McpActivity>,
) -> Result<HttpEndpointServer, String> {
    if port != 0 && port < 1024 {
        return Err(
            "The remote MCP port must be between 1024 and 65535, or 0 to choose a free port."
                .to_string(),
        );
    }
    HttpEndpointServer::start(
        HttpEndpointConfig {
            port,
            bearer_token,
            limits,
        },
        backend,
        activity,
    )
}
