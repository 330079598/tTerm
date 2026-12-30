//! MCP domain types, authorization, outward host views and credential
//! redaction.
//!
//! Everything here is independent of the window, the transport and the
//! credential vault. The policy decision is pure so every combination can be
//! tested without starting the application.

pub mod audit;
pub mod cidr;
pub mod grants;
pub mod host_view;
pub mod local_paths;
pub mod policy;
pub mod redact;
pub mod remote_tls;
pub mod remote_token;
pub mod setup;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

/// The environment variable a local tab uses to name itself to the MCP bridge.
pub const ENV_TAB_ID: &str = "TTERM_TAB_ID";
/// The environment variable carrying a local tab's session nonce to the bridge.
pub const ENV_SESSION_NONCE: &str = "TTERM_SESSION_NONCE";

/// The `list_hosts` tool name.
pub const TOOL_LIST_HOSTS: &str = "list_hosts";
/// The `get_host` tool name.
pub const TOOL_GET_HOST: &str = "get_host";
/// The `run_command` tool name.
pub const TOOL_RUN_COMMAND: &str = "run_command";
/// The `run_command_many` tool name.
pub const TOOL_RUN_COMMAND_MANY: &str = "run_command_many";
/// The `start_job` tool name.
pub const TOOL_START_JOB: &str = "start_job";
/// The `get_job` tool name.
pub const TOOL_GET_JOB: &str = "get_job";
/// The `cancel_job` tool name.
pub const TOOL_CANCEL_JOB: &str = "cancel_job";
/// The `list_sessions` tool name.
pub const TOOL_LIST_SESSIONS: &str = "list_sessions";
/// The `read_session` tool name.
pub const TOOL_READ_SESSION: &str = "read_session";
/// The `search_session_logs` tool name.
pub const TOOL_SEARCH_SESSION_LOGS: &str = "search_session_logs";
/// The `sftp_list` tool name.
pub const TOOL_SFTP_LIST: &str = "sftp_list";
/// The `sftp_stat` tool name.
pub const TOOL_SFTP_STAT: &str = "sftp_stat";
/// The `sftp_read` tool name.
pub const TOOL_SFTP_READ: &str = "sftp_read";
/// The `sftp_write` tool name.
pub const TOOL_SFTP_WRITE: &str = "sftp_write";
/// The `sftp_mkdir` tool name.
pub const TOOL_SFTP_MKDIR: &str = "sftp_mkdir";
/// The `sftp_remove` tool name.
pub const TOOL_SFTP_REMOVE: &str = "sftp_remove";
/// The `sftp_rename` tool name.
pub const TOOL_SFTP_RENAME: &str = "sftp_rename";
/// The `sftp_download` tool name.
pub const TOOL_SFTP_DOWNLOAD: &str = "sftp_download";
/// The `sftp_upload` tool name.
pub const TOOL_SFTP_UPLOAD: &str = "sftp_upload";
/// The `host_metrics` tool name.
pub const TOOL_HOST_METRICS: &str = "host_metrics";
/// The `list_tunnels` tool name.
pub const TOOL_LIST_TUNNELS: &str = "list_tunnels";
/// The `current_context` tool name.
pub const TOOL_CURRENT_CONTEXT: &str = "current_context";
/// The `start_tunnel` tool name.
pub const TOOL_START_TUNNEL: &str = "start_tunnel";
/// The `stop_tunnel` tool name.
pub const TOOL_STOP_TUNNEL: &str = "stop_tunnel";
/// The `open_session` tool name.
pub const TOOL_OPEN_SESSION: &str = "open_session";
/// The `stage_command` tool name.
pub const TOOL_STAGE_COMMAND: &str = "stage_command";
/// The `open_sftp_path` tool name.
pub const TOOL_OPEN_SFTP_PATH: &str = "open_sftp_path";
/// The `focus_session` tool name.
pub const TOOL_FOCUS_SESSION: &str = "focus_session";
/// The `open_monitor` tool name.
pub const TOOL_OPEN_MONITOR: &str = "open_monitor";
/// The `send_to_session` tool name.
pub const TOOL_SEND_TO_SESSION: &str = "send_to_session";
/// The `list_snippets` tool name.
pub const TOOL_LIST_SNIPPETS: &str = "list_snippets";
/// The `run_snippet` tool name.
pub const TOOL_RUN_SNIPPET: &str = "run_snippet";

/// Every phase 1 tool name, in the order the design lists them.
pub const PHASE1_TOOL_NAMES: [&str; 11] = [
    TOOL_LIST_HOSTS,
    TOOL_GET_HOST,
    TOOL_RUN_COMMAND,
    TOOL_LIST_SESSIONS,
    TOOL_READ_SESSION,
    TOOL_SFTP_LIST,
    TOOL_SFTP_STAT,
    TOOL_SFTP_READ,
    TOOL_HOST_METRICS,
    TOOL_LIST_TUNNELS,
    TOOL_CURRENT_CONTEXT,
];

/// Every phase 2 SFTP write tool name.
pub const SFTP_WRITE_TOOL_NAMES: [&str; 6] = [
    TOOL_SFTP_WRITE,
    TOOL_SFTP_MKDIR,
    TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME,
    TOOL_SFTP_DOWNLOAD,
    TOOL_SFTP_UPLOAD,
];

/// Every phase 2 tunnel write tool name.
pub const TUNNEL_WRITE_TOOL_NAMES: [&str; 2] = [TOOL_START_TUNNEL, TOOL_STOP_TUNNEL];

/// Every phase 2 background job tool name.
pub const JOB_TOOL_NAMES: [&str; 3] = [TOOL_START_JOB, TOOL_GET_JOB, TOOL_CANCEL_JOB];

/// Every phase 2 UI handoff tool name.
pub const UI_HANDOFF_TOOL_NAMES: [&str; 5] = [
    TOOL_OPEN_SESSION,
    TOOL_STAGE_COMMAND,
    TOOL_OPEN_SFTP_PATH,
    TOOL_FOCUS_SESSION,
    TOOL_OPEN_MONITOR,
];

/// Every currently available tool name, in the order `tools/list` advertises.
pub const ALL_TOOL_NAMES: [&str; 32] = [
    TOOL_LIST_HOSTS,
    TOOL_GET_HOST,
    TOOL_RUN_COMMAND,
    TOOL_START_JOB,
    TOOL_GET_JOB,
    TOOL_CANCEL_JOB,
    TOOL_LIST_SESSIONS,
    TOOL_READ_SESSION,
    TOOL_SFTP_LIST,
    TOOL_SFTP_STAT,
    TOOL_SFTP_READ,
    TOOL_SFTP_WRITE,
    TOOL_SFTP_MKDIR,
    TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME,
    TOOL_SFTP_DOWNLOAD,
    TOOL_SFTP_UPLOAD,
    TOOL_START_TUNNEL,
    TOOL_STOP_TUNNEL,
    TOOL_HOST_METRICS,
    TOOL_LIST_TUNNELS,
    TOOL_CURRENT_CONTEXT,
    TOOL_OPEN_SESSION,
    TOOL_STAGE_COMMAND,
    TOOL_OPEN_SFTP_PATH,
    TOOL_FOCUS_SESSION,
    TOOL_OPEN_MONITOR,
    TOOL_SEND_TO_SESSION,
    TOOL_LIST_SNIPPETS,
    TOOL_RUN_SNIPPET,
    TOOL_RUN_COMMAND_MANY,
    TOOL_SEARCH_SESSION_LOGS,
];

/// The MCP access level of a host or group.
///
/// The declaration order is the permission order: `Hidden` is the most
/// restrictive and `FullyTrusted` the most permissive, so the effective
/// permission of several caps is their minimum.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum McpAccessLevel {
    /// Not listed and every tool class is denied.
    #[default]
    Hidden,
    /// Inventory and read-only tools only; session reads confirm.
    ReadOnly,
    /// Mutating operations require per-call approval.
    Confirm,
    /// Commands run without approval; writes and session access confirm.
    Trusted,
    /// Commands and file writes run without approval; sessions still confirm.
    FullyTrusted,
}

impl McpAccessLevel {
    /// A stable lowercase label for diagnostics and configuration logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::ReadOnly => "readOnly",
            Self::Confirm => "confirm",
            Self::Trusted => "trusted",
            Self::FullyTrusted => "fullyTrusted",
        }
    }

    /// Whether the level hides the host from the agent completely.
    pub fn is_hidden(self) -> bool {
        self == Self::Hidden
    }

    /// The stricter of two access levels.
    pub fn capped_at(self, ceiling: Self) -> Self {
        self.min(ceiling)
    }
}

/// The authorization class of a tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolClass {
    /// Reads local application data only, without a remote connection.
    #[default]
    Inventory,
    /// Connects to the remote in a read-only way.
    Read,
    /// Runs arbitrary remote commands.
    Exec,
    /// Modifies remote files or local state.
    Write,
    /// Reads text from tabs the user is working in.
    SessionRead,
    /// Injects live input into tabs the user is working in.
    SessionWrite,
    /// Hands a target or draft to the desktop UI for the human to act on.
    UiHandoff,
}

impl ToolClass {
    /// A short label used in approval text and error messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Inventory => "inventory",
            Self::Read => "read",
            Self::Exec => "command execution",
            Self::Write => "write",
            Self::SessionRead => "session read",
            Self::SessionWrite => "session write",
            Self::UiHandoff => "UI handoff",
        }
    }

    /// Whether the user may temporarily allow this class after an approval.
    ///
    /// `SessionWrite` is deliberately never eligible: typing into a live tab
    /// can land in a password prompt or an interactive program, so every call
    /// needs its own approval.
    pub fn temporary_grant_eligible(self) -> bool {
        matches!(self, Self::Exec | Self::Write | Self::SessionRead)
    }
}

/// The grant of one host, including its production guard.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostGrant {
    /// The access level the user gave this host directly.
    #[serde(default)]
    pub access: McpAccessLevel,
    /// Whether the host is guarded as production and capped at `Confirm`.
    #[serde(default)]
    pub protected: bool,
    /// Whether MCP privilege elevation (sudo) is enabled for this non-protected host.
    #[serde(default)]
    pub sudo_allowed: bool,
}

impl HostGrant {
    /// A grant with the given access level and no production guard.
    pub fn new(access: McpAccessLevel) -> Self {
        Self {
            access,
            protected: false,
            sudo_allowed: false,
        }
    }

    /// A grant that is also guarded as a production host.
    pub fn protected(access: McpAccessLevel) -> Self {
        Self {
            access,
            protected: true,
            sudo_allowed: false,
        }
    }
}

/// Global capability-domain toggles from the MCP settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityToggles {
    /// Whether remote command execution is available.
    #[serde(default = "enabled_by_default")]
    pub exec: bool,
    /// Whether SFTP tools are available.
    #[serde(default = "enabled_by_default")]
    pub sftp: bool,
    /// Whether session listing and reading tools are available.
    #[serde(default = "enabled_by_default")]
    pub sessions: bool,
    /// Whether tunnel tools are available.
    #[serde(default = "enabled_by_default")]
    pub tunnels: bool,
    /// Whether UI handoff tools are available.
    #[serde(default = "enabled_by_default")]
    pub ui_handoff: bool,
    /// Whether MCP sudo elevation is enabled globally; off by default.
    #[serde(default)]
    pub sudo: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl Default for CapabilityToggles {
    fn default() -> Self {
        Self {
            exec: true,
            sftp: true,
            sessions: true,
            tunnels: true,
            ui_handoff: true,
            sudo: false,
        }
    }
}

impl CapabilityToggles {
    /// Whether a known tool name is allowed by the domain toggles.
    ///
    /// Unknown tools are not restricted here; their class still goes through
    /// the capability check in the policy decision.
    pub fn allows_tool(&self, tool_name: &str) -> bool {
        match tool_name {
            "run_command" | "run_command_many" | "start_job" | "get_job" | "cancel_job"
            | "list_snippets" | "run_snippet" => self.exec,
            "sftp_list" | "sftp_stat" | "sftp_read" | "sftp_write" | "sftp_mkdir"
            | "sftp_remove" | "sftp_rename" | "sftp_download" | "sftp_upload" => self.sftp,
            "list_sessions" | "read_session" | "search_session_logs" | "send_to_session" => {
                self.sessions
            }
            "list_tunnels" | "start_tunnel" | "stop_tunnel" => self.tunnels,
            "stage_command" | "open_sftp_path" | "focus_session" | "open_monitor"
            | "open_session" => self.ui_handoff,
            _ => true,
        }
    }

    /// Whether a tool class is allowed when no tool name is known.
    pub fn allows_class(&self, tool_class: ToolClass) -> bool {
        match tool_class {
            ToolClass::Inventory | ToolClass::Read => true,
            ToolClass::Exec => self.exec,
            ToolClass::Write => self.sftp && self.tunnels,
            ToolClass::SessionRead | ToolClass::SessionWrite => self.sessions,
            ToolClass::UiHandoff => self.ui_handoff,
        }
    }
}

/// Client-side restrictions sent by a bridge during the handshake.
///
/// Narrowing can only tighten access, never widen it past the host grant or
/// the global ceiling.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientNarrowing {
    /// The highest access level this connection may use.
    #[serde(default, alias = "maxAccess", skip_serializing_if = "Option::is_none")]
    pub max_access: Option<McpAccessLevel>,
    /// When non-empty, only hosts in these group paths are reachable.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

/// A time-bounded approval for one host and one tool class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporaryGrant {
    /// The host id the grant applies to.
    pub host_id: String,
    /// The tool class the user approved.
    pub tool_class: ToolClass,
    /// Unix time in seconds after which the grant stops being active.
    pub expires_at_secs: u64,
}

impl TemporaryGrant {
    /// Builds a temporary grant, refusing classes that are never eligible.
    pub fn new(
        host_id: impl Into<String>,
        tool_class: ToolClass,
        now_secs: u64,
        duration_secs: u64,
    ) -> Result<Self, String> {
        if !tool_class.temporary_grant_eligible() {
            return Err(format!(
                "Temporary grants are not allowed for the {} tool class.",
                tool_class.label()
            ));
        }
        if duration_secs == 0 {
            return Err("A temporary grant must last at least one second.".to_string());
        }
        Ok(Self {
            host_id: host_id.into(),
            tool_class,
            expires_at_secs: now_secs.saturating_add(duration_secs),
        })
    }

    /// Whether this grant still applies at the given time.
    pub fn is_active(&self, host_id: Option<&str>, tool_class: ToolClass, now_secs: u64) -> bool {
        host_id == Some(self.host_id.as_str())
            && self.tool_class == tool_class
            && now_secs < self.expires_at_secs
    }
}

/// What the user chose in the approval dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "camelCase")]
pub enum ApprovalDecision {
    /// Refuse the call.
    Deny,
    /// Allow only this one call.
    AllowOnce,
    /// Allow this tool class on this host for a limited time.
    AllowTemporary {
        /// How long the temporary grant lasts, in seconds.
        duration_secs: u64,
    },
}

/// The policy engine's answer for one tool call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecision {
    /// The call may run without asking the user.
    Allow,
    /// The call is refused; the string explains why and is shown to the agent.
    Deny(String),
    /// The call needs the user's approval in the application UI.
    Confirm(Box<ConfirmSpec>),
}

/// A file-write preview shown in the approval dialog.
///
/// The preview is kept outside the audited tool arguments so file bodies never
/// enter the audit summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritePreview {
    /// The remote file path being written.
    pub path: String,
    /// The byte length of the new content.
    pub content_bytes: u64,
    /// Whether the write will create a new file.
    pub is_new: bool,
    /// The existing text when the target is a previewable regular text file.
    pub previous_text: Option<String>,
    /// The new text content, used only to build the dialog diff.
    pub new_text: String,
}

/// The direction of an MCP SFTP file transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SftpTransferDirection {
    /// Download a remote file to the local computer.
    Download,
    /// Upload a local file to the remote host.
    Upload,
}

/// An SFTP transfer preview shown in the approval dialog.
///
/// The preview is kept outside the audited tool arguments so file bodies never
/// enter the audit summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpTransferPreview {
    /// Whether the transfer downloads or uploads a file.
    pub direction: SftpTransferDirection,
    /// The remote file path involved in the transfer.
    pub remote_path: String,
    /// The local file path involved in the transfer.
    pub local_path: String,
    /// The file size in bytes when known.
    pub size_bytes: u64,
    /// Whether the destination file already exists.
    pub destination_exists: bool,
    /// Whether an existing destination file will be overwritten.
    pub overwrite: bool,
}

/// A session-write preview shown in the approval dialog.
///
/// The preview is kept outside the audited tool arguments so the typed text
/// and the tab's screen contents never enter the audit summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWritePreview {
    /// The target tab id.
    pub session_id: String,
    /// The redacted last lines of the target tab.
    pub tail: String,
    /// The text that will be typed into the tab.
    pub text: String,
}

/// Details the approval dialog and audit log need for a confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmSpec {
    /// The class of the tool being confirmed.
    pub tool_class: ToolClass,
    /// The host the call targets, when it targets one.
    pub host_id: Option<String>,
    /// Whether the host or one of its groups is guarded as production.
    pub protected: bool,
    /// Whether the user may offer a temporary grant for this call.
    pub temporary_grant_eligible: bool,
    /// Whether this confirmation is for an elevated sudo command.
    pub sudo: bool,
    /// A short explanation of why approval is needed.
    pub reason: String,
    /// An optional file-write preview for the dialog, never audited.
    pub write_preview: Option<WritePreview>,
    /// An optional session-write preview for the dialog, never audited.
    pub session_preview: Option<SessionWritePreview>,
    /// An optional SFTP transfer preview for the dialog, never audited.
    pub transfer_preview: Option<SftpTransferPreview>,
}

/// Everything the pure authorization decision depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyInput {
    /// Whether the MCP master switch is on.
    pub enabled: bool,
    /// The id of the host being accessed, used to match temporary grants.
    pub host_id: Option<String>,
    /// The normalized or stored group path of the host, used by group narrowing.
    pub host_group_path: Option<String>,
    /// Whether the call arrived over a remote (non-local) MCP connection.
    pub is_remote: bool,
    /// The host's own grant and production guard.
    pub host_grant: HostGrant,
    /// The class of the tool being called.
    pub tool_class: ToolClass,
    /// The concrete tool name, used for capability-domain toggles when known.
    pub tool_name: Option<String>,
    /// The highest access level any host may have.
    pub global_ceiling: McpAccessLevel,
    /// Bridge-supplied narrowing for this connection.
    pub client_narrowing: ClientNarrowing,
    /// Global capability-domain toggles.
    pub capabilities: CapabilityToggles,
    /// Whether this call requests elevated sudo execution.
    pub sudo_requested: bool,
    /// Temporary grants active for this connection.
    pub temporary_grants: Vec<TemporaryGrant>,
    /// The current time in unix seconds.
    pub now_secs: u64,
}

impl Default for PolicyInput {
    fn default() -> Self {
        Self {
            enabled: false,
            host_id: None,
            host_group_path: None,
            is_remote: false,
            host_grant: HostGrant::default(),
            tool_class: ToolClass::default(),
            tool_name: None,
            global_ceiling: McpAccessLevel::FullyTrusted,
            client_narrowing: ClientNarrowing::default(),
            capabilities: CapabilityToggles::default(),
            sudo_requested: false,
            temporary_grants: Vec::new(),
            now_secs: 0,
        }
    }
}
