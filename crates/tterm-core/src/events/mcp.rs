//! Approval events for the application's MCP backend.
//!
//! The backend runs off the UI thread, so an approval request reaches the
//! window through the shared event sink and its answer returns through the
//! prompt broker.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::mcp::{SessionWritePreview, SftpTransferPreview, ToolClass, WritePreview};

/// How a `read_session` approval request will read the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionReadMode {
    /// The visible screen area.
    Screen,
    /// The last lines including scrollback.
    Tail,
    /// The previous command and its output.
    LastCommand,
}

/// The resolved tab and reading options shown in a `read_session` approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionReadPreview {
    /// The stable id of the tab that will be read.
    pub session_id: String,
    /// The tab title shown to the user.
    pub title: String,
    /// The reading mode that will actually run.
    pub mode: SessionReadMode,
    /// The maximum number of lines that will be returned.
    pub lines: u32,
}

/// One MCP tool call waiting for the user's decision in the dialog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpApprovalRequest {
    /// The prompt broker request ID.
    pub request_id: String,
    /// The connection that made the call, used to scope temporary grants.
    pub connection_id: String,
    /// The tool being called.
    pub tool_name: String,
    /// The tool's authorization class.
    pub tool_class: ToolClass,
    /// The resolved host id, when the call targets a saved host.
    pub host_id: Option<String>,
    /// The resolved host display name, when known.
    pub host_name: Option<String>,
    /// The host's group path, when known.
    pub host_group_path: Option<String>,
    /// The host address, when known.
    pub host_address: Option<String>,
    /// Whether the host or an ancestor group is guarded as production.
    pub protected: bool,
    /// Whether the dialog may offer a temporary grant for this call.
    pub temporary_grant_eligible: bool,
    /// Whether the command requests elevated sudo execution.
    #[serde(default)]
    pub sudo: bool,
    /// The validated or raw tool arguments.
    pub arguments: Value,
    /// The client name reported by the caller.
    pub client_name: Option<String>,
    /// The client version reported by the caller.
    pub client_version: Option<String>,
    /// The parent process name reported by the caller.
    pub parent_name: Option<String>,
    /// Why policy requires confirmation.
    pub reason: String,
    /// An optional file-write preview shown only in the dialog.
    pub write_preview: Option<WritePreview>,
    /// An optional session-write preview shown only in the dialog.
    pub session_preview: Option<SessionWritePreview>,
    /// An optional SFTP transfer preview shown only in the dialog.
    pub transfer_preview: Option<SftpTransferPreview>,
    /// The resolved `read_session` tab and options shown only in the dialog.
    pub session_read_preview: Option<SessionReadPreview>,
}

/// MCP approval requests and their dismissals.
#[derive(Debug, Clone, PartialEq)]
pub enum McpEvent {
    /// Show a new approval request.
    ApprovalRequest(Box<McpApprovalRequest>),
    /// The request was answered, timed out, cancelled or disconnected.
    ApprovalExpired(String),
    /// A successful `read_session` read one tab; the event carries only its id.
    SessionRead {
        /// The stable session tab id that was read.
        tab_id: String,
    },
}

impl McpEvent {
    /// Returns the stable event name.
    pub fn name(&self) -> super::EventName {
        super::EventName::Static(match self {
            Self::ApprovalRequest(_) => "mcp-approval-request",
            Self::ApprovalExpired(_) => "mcp-approval-expired",
            Self::SessionRead { .. } => "mcp-session-read",
        })
    }

    /// Approval prompts and being-read marks are global to the application window.
    pub fn target(&self) -> super::EventTarget {
        super::EventTarget::Any
    }
}
