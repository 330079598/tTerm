//! Starts the local MCP endpoint for the running GPUI application.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tterm_core::config::mcp_file::{
    McpLimits, McpRemoteAccess, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::mcp::cidr::{parse_cidr_list, validate_lan_bind_address};
use tterm_core::mcp::remote_tls::{
    build_rustls_server_config_in, generate_local_ca_and_server_cert_in, load_tls_material_in,
};
use tterm_core::services::AppServices;
use tterm_mcp::backend::McpBackend;
use tterm_mcp::endpoint::activity::McpActivity;
use tterm_mcp::endpoint::http::{HttpEndpointConfig, HttpEndpointMode, HttpEndpointServer};
use tterm_mcp::endpoint::{EndpointServer, start_with_activity};

use super::backend::GpuiMcpBackend;
use super::pump::PumpHandle;

const MODE_SSH_TUNNEL: &str = "sshTunnel";
const MODE_LAN_HTTPS: &str = "lanHttps";

/// Configuration inputs for starting the optional remote MCP HTTP/HTTPS endpoint.
pub(crate) struct RemoteEndpointStart<'a> {
    pub config_dir: &'a Path,
    pub remote: &'a McpRemoteAccess,
    pub bearer_token: String,
    pub backend: Arc<dyn McpBackend>,
    pub limits: McpLimits,
    pub activity: Arc<McpActivity>,
}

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

/// Validates the remote configuration and starts its listener.
pub(crate) fn start_remote_endpoint(
    params: RemoteEndpointStart<'_>,
) -> Result<HttpEndpointServer, String> {
    if params.remote.port != 0 && params.remote.port < 1024 {
        return Err(
            "The remote MCP port must be between 1024 and 65535, or 0 to choose a free port."
                .to_string(),
        );
    }
    match params.remote.mode.as_str() {
        MODE_SSH_TUNNEL => start_ssh_tunnel_endpoint(params),
        MODE_LAN_HTTPS => start_lan_https_endpoint(params),
        other => Err(format!("Unsupported MCP remote access mode: {other}")),
    }
}

fn start_ssh_tunnel_endpoint(
    params: RemoteEndpointStart<'_>,
) -> Result<HttpEndpointServer, String> {
    HttpEndpointServer::start(
        HttpEndpointConfig {
            mode: HttpEndpointMode::LoopbackHttp {
                port: params.remote.port,
            },
            bearer_token: params.bearer_token,
            limits: params.limits,
        },
        params.backend,
        params.activity,
    )
}

fn start_lan_https_endpoint(params: RemoteEndpointStart<'_>) -> Result<HttpEndpointServer, String> {
    let RemoteEndpointStart {
        config_dir,
        remote,
        bearer_token,
        backend,
        limits,
        activity,
    } = params;
    if !remote.https {
        return Err(
            "The lanHttps MCP remote access mode requires TLS; enable HTTPS before starting the LAN listener."
                .to_string(),
        );
    }
    let bind_addr = validate_lan_bind_address(&remote.bind_address)?;
    let allowed_cidrs = parse_cidr_list(&remote.allowed_cidrs)?;
    let now_unix = current_unix_seconds()?;
    let mut pin_after_build = None;
    let expected_fingerprint = match load_tls_material_in(config_dir)? {
        None => {
            let material = generate_local_ca_and_server_cert_in(config_dir, bind_addr)?;
            persist_pinned_fingerprint(config_dir, &material.fingerprint_sha256)?;
            material.fingerprint_sha256
        }
        Some(existing) => match remote.pinned_cert_fingerprint.as_ref() {
            Some(pinned) => pinned.clone(),
            None => {
                let fingerprint = existing.fingerprint_sha256;
                pin_after_build = Some(fingerprint.clone());
                fingerprint
            }
        },
    };
    let (tls_config, _) =
        build_rustls_server_config_in(config_dir, Some(&expected_fingerprint), now_unix)?;
    if let Some(fingerprint) = pin_after_build {
        persist_pinned_fingerprint(config_dir, &fingerprint)?;
    }
    HttpEndpointServer::start(
        HttpEndpointConfig {
            mode: HttpEndpointMode::LanHttps {
                bind_addr,
                port: remote.port,
                tls_config,
                allowed_cidrs,
            },
            bearer_token,
            limits,
        },
        backend,
        activity,
    )
}

fn current_unix_seconds() -> Result<i64, String> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| {
            format!("Failed to read the system clock for MCP TLS validation: {error}")
        })?;
    i64::try_from(duration.as_secs())
        .map_err(|_| "The system clock is outside the supported MCP TLS range.".to_string())
}

fn persist_pinned_fingerprint(config_dir: &Path, fingerprint: &str) -> Result<(), String> {
    let mut settings = load_mcp_settings_in(config_dir)?;
    settings.remote_access.pinned_cert_fingerprint = Some(fingerprint.to_string());
    save_mcp_settings_in(config_dir, &settings)
}

#[cfg(test)]
#[path = "startup_tests.rs"]
mod tests;
