//! The AI access (MCP) page's loaded settings, grants, hosts and status.

use gpui_kit::Entity;
use gpui_kit::component::input::InputState;
use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::mcp::McpAccessLevel;
use tterm_core::mcp::audit::{AuditRecord, AuditResult};
use tterm_core::mcp::setup::SetupStatus;
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::profiles::types::ProfileGroup;
use tterm_mcp::endpoint::activity::McpActivitySnapshot;
use tterm_mcp::endpoint::registry::ConnectedClient;

use crate::mcp::endpoint_host::RemoteEndpointStatus;

/// Every access level in permission order.
pub(crate) const ACCESS_LEVELS: [McpAccessLevel; 5] = [
    McpAccessLevel::Hidden,
    McpAccessLevel::ReadOnly,
    McpAccessLevel::Confirm,
    McpAccessLevel::Trusted,
    McpAccessLevel::FullyTrusted,
];

/// The policy switch the user toggled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PolicyToggle {
    Exec,
    Sftp,
    Sessions,
    Tunnels,
    UiHandoff,
    Sudo,
    LocalSessions,
    ExposeAddresses,
    AllowLaunchFromBridge,
}

impl PolicyToggle {
    /// Applies this switch to the settings copy that will be saved.
    pub(crate) fn apply(self, settings: &mut McpSettings, checked: bool) {
        match self {
            Self::Exec => settings.capabilities.exec = checked,
            Self::Sftp => settings.capabilities.sftp = checked,
            Self::Sessions => settings.capabilities.sessions = checked,
            Self::Tunnels => settings.capabilities.tunnels = checked,
            Self::UiHandoff => settings.capabilities.ui_handoff = checked,
            Self::Sudo => settings.capabilities.sudo = checked,
            Self::LocalSessions => settings.local_sessions_visible = checked,
            Self::ExposeAddresses => settings.expose_addresses = checked,
            Self::AllowLaunchFromBridge => settings.allow_launch_from_bridge = checked,
        }
    }
}

/// The active tab of the MCP settings page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum McpSubTab {
    #[default]
    Overview,
    Policy,
    Grants,
    Audit,
}

/// Pending §9.11 risk confirmation before enabling MCP sudo globally, for one
/// host, or for a batch of selected hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingSudoConfirmation {
    Global,
    Host {
        host_id: String,
        host_name: String,
    },
    Batch {
        host_ids: Vec<String>,
        skipped_protected: usize,
    },
}

/// The approval timeout field and the saved value it last showed.
pub(crate) struct TimeoutInput {
    pub(crate) input: Entity<InputState>,
    pub(crate) synced: u32,
}

/// The audit filter and retention fields, created with the page's window.
pub(crate) struct AuditInputs {
    pub(crate) host: Entity<InputState>,
    pub(crate) client: Entity<InputState>,
    pub(crate) retention: Entity<InputState>,
    pub(crate) retention_synced: u32,
}

/// The remote-access port field and the saved port it last showed.
pub(crate) struct RemotePortInput {
    pub(crate) input: Entity<InputState>,
    pub(crate) synced: u16,
}

/// The LAN HTTPS bind-address and CIDR allowlist fields and their last synced values.
pub(crate) struct RemoteLanInputs {
    pub(crate) bind_address: Entity<InputState>,
    pub(crate) cidrs: Entity<InputState>,
    pub(crate) synced_bind: String,
    pub(crate) synced_cidrs: String,
}

/// Everything the MCP page shows, without client handles so tests can read it.
#[derive(Default)]
pub(crate) struct McpSettingState {
    pub(crate) settings: Option<McpSettings>,
    pub(crate) grants: McpGrants,
    pub(crate) hosts: Vec<McpHostRecord>,
    pub(crate) groups: Vec<ProfileGroup>,
    /// Whether the settings, grants, hosts and groups finished loading.
    pub(crate) loaded: bool,
    pub(crate) load_error: Option<String>,
    pub(crate) save_error: Option<String>,
    pub(crate) grants_error: Option<String>,
    /// Whether a settings or grant write is running.
    pub(crate) saving: bool,
    /// The one-time risk explanation is waiting for the user.
    pub(crate) confirm_risk: bool,
    /// The audit-log clear confirmation is waiting for the user.
    pub(crate) confirm_clear_audit: bool,
    /// The §9.11 sudo risk confirmation is waiting for the user.
    pub(crate) confirming_sudo_risk: Option<PendingSudoConfirmation>,
    /// The active page tab.
    pub(crate) active_tab: McpSubTab,
    /// The grants tree's query, filter, collapse and selection state.
    pub(crate) grants_ui: super::grants_state::GrantsUiState,
    /// Whether this window installed the MCP endpoint controller.
    pub(crate) endpoint_available: bool,
    pub(crate) listening: bool,
    pub(crate) last_start_error: Option<String>,
    pub(crate) endpoint_error: Option<String>,
    pub(crate) clients: Vec<ConnectedClient>,
    pub(crate) activity: Option<McpActivitySnapshot>,
    pub(crate) copy_error: Option<String>,
    pub(crate) copied: bool,
    /// The detected clients and their configuration state.
    pub(crate) setup: Option<SetupStatus>,
    pub(crate) setup_error: Option<String>,
    pub(crate) setup_busy: bool,
    pub(crate) audit_rows: Vec<AuditRecord>,
    pub(crate) audit_total: u64,
    pub(crate) audit_loaded: bool,
    pub(crate) audit_loading: bool,
    pub(crate) audit_result_filter: Option<AuditResult>,
    /// Whether the audit list only shows calls made over remote connections.
    pub(crate) audit_remote_only: bool,
    pub(crate) audit_load_error: Option<String>,
    pub(crate) audit_clear_error: Option<String>,
    pub(crate) audit_export_error: Option<String>,
    /// The remote-access listener's live state.
    pub(crate) remote_status: RemoteEndpointStatus,
    /// Masked preview of the remote bearer token, never the full value.
    pub(crate) remote_token_preview: Option<String>,
    pub(crate) remote_token_copied: bool,
    pub(crate) remote_port_error: Option<String>,
    pub(crate) remote_error: Option<String>,
    /// The first-enable remote risk confirmation is waiting for the user.
    pub(crate) confirming_remote_risk: bool,
    /// The active remote TLS certificate SHA-256 fingerprint, when one exists.
    pub(crate) remote_tls_fingerprint: Option<String>,
    /// Whether a tTerm-generated local CA certificate can be exported.
    pub(crate) remote_tls_has_ca: bool,
    /// The last successful LAN HTTPS action message.
    pub(crate) remote_lan_notice: Option<String>,
    /// The last LAN HTTPS validation or operation error.
    pub(crate) remote_lan_error: Option<String>,
}
