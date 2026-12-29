//! Starts the local MCP endpoint for the running GPUI application.

use std::path::PathBuf;
use std::sync::Arc;

use tterm_core::config::mcp_file::McpLimits;
use tterm_core::services::AppServices;
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::{EndpointServer, start};

use super::backend::GpuiMcpBackend;
use super::pump::PumpHandle;

/// Builds the GPUI backend and starts the local endpoint listener.
pub(crate) fn start_endpoint(
    identifier: String,
    cache_dir: PathBuf,
    services: Arc<AppServices>,
    pump: PumpHandle,
    limits: McpLimits,
) -> Result<EndpointServer, String> {
    let backend: Arc<dyn McpBackend> = Arc::new(GpuiMcpBackend::new(services, pump));
    start(identifier, cache_dir, backend, limits)
}
