//! Starts the local MCP endpoint for the running GPUI application.

use std::path::PathBuf;
use std::sync::Arc;

use tterm_core::config::mcp_file::McpLimits;
use tterm_core::services::AppServices;
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::activity::McpActivity;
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
