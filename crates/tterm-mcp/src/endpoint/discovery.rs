//! The discovery file an MCP bridge reads before connecting.
//!
//! The file is written atomically with owner-only permissions and removed
//! together with the listener. It carries the protocol version, transport and
//! endpoint address, and on Windows the token file path.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tterm_platform::native::local_endpoint::{self, LocalEndpoint};

/// The discovery file format version understood by this build.
pub const PROTOCOL_VERSION: u32 = 1;

/// How a bridge reaches the local MCP endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    /// A Unix domain socket.
    Unix,
    /// A loopback listener protected by a token file.
    Loopback,
}

/// Contents of `<ipc_dir>/<identifier>.mcp.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    /// The discovery format version, currently `1`.
    pub protocol_version: u32,
    /// The application identifier the endpoint belongs to.
    pub identifier: String,
    /// The platform transport used by the endpoint.
    pub transport: Transport,
    /// The socket path on Unix or `127.0.0.1:<port>` on Windows.
    pub endpoint: String,
    /// The token file path on Windows; absent on Unix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_path: Option<String>,
}

impl Discovery {
    /// Builds discovery metadata from a just-bound local endpoint.
    pub(crate) fn from_endpoint(
        identifier: &str,
        endpoint: &LocalEndpoint,
    ) -> Result<Self, String> {
        #[cfg(unix)]
        {
            let endpoint = endpoint
                .path()
                .to_str()
                .ok_or_else(|| "The MCP endpoint socket path is not valid UTF-8.".to_string())?
                .to_string();
            Ok(Self {
                protocol_version: PROTOCOL_VERSION,
                identifier: identifier.to_string(),
                transport: Transport::Unix,
                endpoint,
                token_path: None,
            })
        }
        #[cfg(windows)]
        {
            let port = local_endpoint::read_port_file(endpoint.path()).ok_or_else(|| {
                format!(
                    "The MCP endpoint port file {} is not readable.",
                    endpoint.path().display()
                )
            })?;
            let token_path = endpoint
                .token_path()
                .ok_or_else(|| "The MCP endpoint did not publish a token file.".to_string())?
                .to_str()
                .ok_or_else(|| "The MCP endpoint token path is not valid UTF-8.".to_string())?
                .to_string();
            Ok(Self {
                protocol_version: PROTOCOL_VERSION,
                identifier: identifier.to_string(),
                transport: Transport::Loopback,
                endpoint: format!("127.0.0.1:{port}"),
                token_path: Some(token_path),
            })
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (identifier, endpoint);
            Err("Local endpoints are not supported on this platform.".to_string())
        }
    }
}

/// The discovery file path inside `ipc_dir`.
pub fn path(ipc_dir: &Path, identifier: &str) -> PathBuf {
    ipc_dir.join(format!("{identifier}.mcp.json"))
}

/// Writes the discovery file atomically with owner-only permissions.
pub fn write(path: &Path, discovery: &Discovery) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(discovery)
        .map_err(|error| format!("Failed to serialize the MCP discovery file: {error}"))?;
    tterm_core::config::atomic::atomic_write_private(path, &bytes)?;
    if let Err(error) = local_endpoint::set_owner_only_permissions(path) {
        let _ = std::fs::remove_file(path);
        return Err(format!(
            "Failed to protect the MCP discovery file {}: {error}",
            path.display()
        ));
    }
    Ok(())
}

/// Reads and validates a discovery file.
pub fn read(path: &Path) -> Result<Discovery, String> {
    let contents = std::fs::read_to_string(path).map_err(|error| {
        format!(
            "Failed to read the MCP discovery file {}: {error}",
            path.display()
        )
    })?;
    let discovery: Discovery = serde_json::from_str(&contents).map_err(|error| {
        format!(
            "The MCP discovery file {} is not valid: {error}",
            path.display()
        )
    })?;
    if discovery.protocol_version != PROTOCOL_VERSION {
        return Err(format!(
            "The MCP discovery file {} uses unsupported protocol version {}.",
            path.display(),
            discovery.protocol_version
        ));
    }
    Ok(discovery)
}
