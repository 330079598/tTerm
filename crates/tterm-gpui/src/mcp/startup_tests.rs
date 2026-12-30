//! Unit tests for remote MCP endpoint startup and TLS pinning.

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use tempfile::tempdir;
use tterm_core::config::mcp_file::{
    McpLimits, McpRemoteAccess, McpSettings, load_mcp_settings_in, save_mcp_settings_in,
};
use tterm_core::mcp::remote_tls::{
    ca_cert_path, generate_local_ca_and_server_cert_in, load_tls_material_in,
};
use tterm_core::remote_exec::ExecRequest;
use tterm_mcp::backend::{
    Authorization, CancelToken, ConnectionInfo, McpBackend, ToolCallContext, ToolsContext,
};
use tterm_mcp::endpoint::activity::McpActivity;
use tterm_mcp::endpoint::http::HttpEndpointServer;
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::hosts::{GetHostRequest, HostDetail, ListHostsRequest, ListHostsResult};
use tterm_mcp::tools::metrics::{HostMetrics, HostMetricsRequest};
use tterm_mcp::tools::sessions::{ReadSessionRequest, SessionSummary, SessionText};
use tterm_mcp::tools::sftp::{
    SftpListRequest, SftpListResult, SftpReadRequest, SftpReadResult, SftpStatRequest,
    SftpStatResult,
};
use tterm_mcp::tools::sftp_write::{
    SftpMkdirRequest, SftpMkdirResult, SftpPrepareWriteRequest, SftpPrepareWriteResult,
    SftpRemoveRequest, SftpRemoveResult, SftpRenameRequest, SftpRenameResult, SftpWriteRequest,
    SftpWriteResult,
};
use tterm_mcp::tools::tunnels::{CurrentContext, TunnelRequest, TunnelSummary, TunnelTarget};

use super::{RemoteEndpointStart, start_remote_endpoint};

const TEST_BACKEND_ERROR: &str = "The startup test backend does not implement MCP calls.";

struct StubBackend;

#[async_trait]
impl McpBackend for StubBackend {
    async fn list_tools_context(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<ToolsContext, String> {
        Ok(ToolsContext::default())
    }

    async fn authorize(
        &self,
        _call: &ToolCallContext,
        _cancel: &CancelToken,
    ) -> Result<Authorization, String> {
        Ok(Authorization::Allow { approved: false })
    }

    async fn list_hosts(
        &self,
        _request: ListHostsRequest,
        _connection: &ConnectionInfo,
    ) -> Result<ListHostsResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn get_host(
        &self,
        _request: GetHostRequest,
        _connection: &ConnectionInfo,
    ) -> Result<HostDetail, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn run_command(
        &self,
        _request: ExecRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn list_sessions(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<SessionSummary>, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn read_session(
        &self,
        _request: ReadSessionRequest,
        _connection: &ConnectionInfo,
    ) -> Result<SessionText, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_list(
        &self,
        _request: SftpListRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpListResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_stat(
        &self,
        _request: SftpStatRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpStatResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_read(
        &self,
        _request: SftpReadRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpReadResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_prepare_write(
        &self,
        _request: SftpPrepareWriteRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpPrepareWriteResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_write(
        &self,
        _request: SftpWriteRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpWriteResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_mkdir(
        &self,
        _request: SftpMkdirRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpMkdirResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_remove(
        &self,
        _request: SftpRemoveRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpRemoveResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn sftp_rename(
        &self,
        _request: SftpRenameRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<SftpRenameResult, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn host_metrics(
        &self,
        _request: HostMetricsRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<HostMetrics, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn list_tunnels(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<Vec<TunnelSummary>, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn resolve_tunnel(
        &self,
        _request: TunnelRequest,
        _connection: &ConnectionInfo,
    ) -> Result<TunnelTarget, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn start_tunnel(
        &self,
        _request: TunnelRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn stop_tunnel(
        &self,
        _request: TunnelRequest,
        _cancel: CancelToken,
        _connection: &ConnectionInfo,
    ) -> Result<TunnelSummary, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }

    async fn current_context(
        &self,
        _connection: &ConnectionInfo,
    ) -> Result<CurrentContext, String> {
        Err(TEST_BACKEND_ERROR.to_string())
    }
}

fn lan_remote() -> McpRemoteAccess {
    McpRemoteAccess {
        enabled: true,
        port: 0,
        mode: "lanHttps".to_string(),
        bind_address: "127.0.0.1".to_string(),
        allowed_cidrs: vec!["127.0.0.0/8".to_string()],
        https: true,
        pinned_cert_fingerprint: None,
        ..McpRemoteAccess::default()
    }
}

fn start_blocking(
    config_dir: &Path,
    remote: &McpRemoteAccess,
) -> Result<HttpEndpointServer, String> {
    start_remote_endpoint(RemoteEndpointStart {
        config_dir,
        remote,
        bearer_token: "test-remote-token".to_string(),
        backend: Arc::new(StubBackend),
        limits: McpLimits::default(),
        activity: Arc::new(McpActivity::new()),
    })
}

#[test]
fn lan_https_rejects_plaintext_http() {
    let dir = tempdir().expect("create temporary config directory");
    let mut remote = lan_remote();
    remote.https = false;
    let error = start_blocking(dir.path(), &remote)
        .err()
        .expect("plaintext LAN access must fail");
    assert!(error.contains("HTTPS") || error.contains("TLS"), "{error}");
    assert!(!dir.path().join("mcp-tls").exists());
}

#[test]
fn lan_https_rejects_missing_and_wildcard_bind_addresses() {
    let dir = tempdir().expect("create temporary config directory");
    for address in ["", "   ", "0.0.0.0", "::"] {
        let mut remote = lan_remote();
        remote.bind_address = address.to_string();
        let error = start_blocking(dir.path(), &remote)
            .err()
            .unwrap_or_else(|| panic!("bind address '{address}' must be rejected"));
        assert!(
            error.contains("bind address") || error.contains("interface"),
            "{address}: {error}"
        );
    }
}

#[test]
fn lan_https_rejects_empty_and_wildcard_cidrs() {
    let dir = tempdir().expect("create temporary config directory");
    let cases: Vec<Vec<String>> = vec![
        Vec::new(),
        vec!["0.0.0.0/0".to_string()],
        vec!["::/0".to_string()],
    ];
    for cidrs in cases {
        let mut remote = lan_remote();
        remote.allowed_cidrs = cidrs;
        let error = start_blocking(dir.path(), &remote)
            .err()
            .unwrap_or_else(|| panic!("allowed CIDRs must not be empty or wildcard"));
        assert!(
            error.contains("allowed source network") || error.contains("/0"),
            "{error}"
        );
    }
}

#[test]
fn lan_https_generates_certificates_pins_fingerprint_and_listens() {
    let dir = tempdir().expect("create temporary config directory");
    let remote = lan_remote();
    let server = start_blocking(dir.path(), &remote).expect("LAN HTTPS endpoint must start");
    assert!(
        server.url().starts_with("https://127.0.0.1:"),
        "{}",
        server.url()
    );
    let material = load_tls_material_in(dir.path())
        .expect("load generated TLS material")
        .expect("generated TLS material must exist");
    assert!(ca_cert_path(dir.path()).is_file());
    let settings = load_mcp_settings_in(dir.path()).expect("load saved MCP settings");
    assert_eq!(
        settings.remote_access.pinned_cert_fingerprint.as_deref(),
        Some(material.fingerprint_sha256.as_str())
    );
}

#[test]
fn lan_https_rejects_changed_certificate_fingerprint() {
    let dir = tempdir().expect("create temporary config directory");
    let _material =
        generate_local_ca_and_server_cert_in(dir.path(), IpAddr::V4(Ipv4Addr::LOCALHOST))
            .expect("generate TLS material");
    let mut remote = lan_remote();
    remote.pinned_cert_fingerprint = Some("AA:BB:CC".to_string());
    let settings = McpSettings {
        remote_access: remote.clone(),
        ..McpSettings::default()
    };
    save_mcp_settings_in(dir.path(), &settings).expect("save conflicting pinned fingerprint");
    let error = start_blocking(dir.path(), &remote)
        .err()
        .expect("changed fingerprint must fail");
    assert!(error.contains("fingerprint changed"), "{error}");
}

#[test]
fn lan_https_pins_existing_unpinned_certificate_after_build() {
    let dir = tempdir().expect("create temporary config directory");
    let material =
        generate_local_ca_and_server_cert_in(dir.path(), IpAddr::V4(Ipv4Addr::LOCALHOST))
            .expect("generate TLS material");
    let remote = lan_remote();
    let settings = McpSettings {
        remote_access: remote.clone(),
        ..McpSettings::default()
    };
    save_mcp_settings_in(dir.path(), &settings).expect("save unpinned remote settings");
    let server =
        start_blocking(dir.path(), &remote).expect("unpinned existing certificate must start");
    assert!(server.url().starts_with("https://127.0.0.1:"));
    let saved = load_mcp_settings_in(dir.path()).expect("load saved MCP settings");
    assert_eq!(
        saved.remote_access.pinned_cert_fingerprint.as_deref(),
        Some(material.fingerprint_sha256.as_str())
    );
}
