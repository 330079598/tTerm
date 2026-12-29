//! The private hello frame exchanged before MCP messages begin.
//!
//! The frame is not part of MCP: the endpoint consumes it to authenticate a
//! Windows loopback client and to record client narrowing, tab context and
//! parent-process display fields on the connection.

use serde::{Deserialize, Serialize};
use tterm_core::mcp::ClientNarrowing;

use crate::backend::{ConnectionInfo, TabContext};

/// The only hello frame version this build accepts.
pub const HELLO_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct HelloParent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub(crate) struct HelloContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_nonce: Option<u64>,
}

#[derive(Debug, Serialize)]
struct HelloOutgoing {
    #[serde(rename = "tterm_bridge")]
    bridge: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    bridge_pid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<HelloParent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<HelloContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    narrowing: Option<ClientNarrowing>,
}

#[derive(Debug, Deserialize)]
struct HelloIncoming {
    #[serde(rename = "tterm_bridge", default)]
    bridge: u32,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    parent: Option<HelloParent>,
    #[serde(default)]
    context: Option<HelloContext>,
    #[serde(default)]
    narrowing: Option<ClientNarrowing>,
}

/// Serializes one bridge hello frame without its trailing newline.
pub(crate) fn encode_hello(
    token: Option<&str>,
    bridge_pid: u32,
    parent_pid: Option<u32>,
    parent_name: Option<String>,
    context: Option<&TabContext>,
    narrowing: &ClientNarrowing,
) -> Result<Vec<u8>, String> {
    let parent = if parent_pid.is_some() || parent_name.is_some() {
        Some(HelloParent {
            pid: parent_pid,
            name: parent_name,
        })
    } else {
        None
    };
    let context = context.map(|context| HelloContext {
        tab_id: Some(context.tab_id.clone()),
        session_nonce: context.session_nonce,
    });
    let message = HelloOutgoing {
        bridge: HELLO_VERSION,
        token: token.map(str::to_string),
        bridge_pid,
        parent,
        context,
        narrowing: Some(narrowing.clone()),
    };
    serde_json::to_vec(&message)
        .map_err(|error| format!("Failed to encode the MCP bridge hello: {error}"))
}

/// Parses a hello frame and converts it into connection metadata.
pub(crate) fn parse_hello(
    line: &[u8],
    expected_token: Option<&str>,
) -> Result<ConnectionInfo, String> {
    let text = std::str::from_utf8(line)
        .map_err(|_| "The MCP bridge hello frame must be valid UTF-8.".to_string())?;
    let hello: HelloIncoming = serde_json::from_str(text)
        .map_err(|error| format!("The MCP bridge hello frame is not valid: {error}"))?;
    if hello.bridge != HELLO_VERSION {
        return Err("The MCP bridge hello frame has an unsupported version.".to_string());
    }
    if let Some(expected) = expected_token
        && hello.token.as_deref() != Some(expected)
    {
        return Err("The MCP bridge token did not match.".to_string());
    }
    let (parent_pid, parent_name) = match hello.parent {
        Some(parent) => (parent.pid, parent.name),
        None => (None, None),
    };
    let tab_context = hello.context.and_then(|context| {
        let tab_id = context.tab_id?;
        if tab_id.is_empty() {
            return None;
        }
        Some(TabContext {
            tab_id,
            session_nonce: context.session_nonce,
        })
    });
    Ok(ConnectionInfo {
        narrowing: hello.narrowing,
        tab_context,
        parent_pid,
        parent_name,
        ..ConnectionInfo::default()
    })
}
