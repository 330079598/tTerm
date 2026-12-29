//! Connection policy a tunnel uses when it dials and reconnects.
//!
//! User-started tunnels keep the interactive behavior of the tunnels page,
//! while tunnels started by MCP never prompt and never forward the local SSH
//! agent. The policy is carried by each running tunnel so reconnects and
//! session sharing keep the behavior of the start that created them.

use crate::ssh::types::HostKeyVerificationMode;

/// Who started a tunnel and which SSH policy it must use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TunnelConnectionPolicy {
    /// Started by the user from the tunnels page, tray or auto-start.
    #[default]
    User,
    /// Started by an MCP `start_tunnel` call.
    Mcp,
}

impl TunnelConnectionPolicy {
    /// Host-key verification used for every connection attempt of this tunnel.
    pub fn host_key_mode(self) -> HostKeyVerificationMode {
        match self {
            Self::User => HostKeyVerificationMode::PromptAndPersist,
            Self::Mcp => HostKeyVerificationMode::RequirePinnedHostKey,
        }
    }

    /// Whether the local SSH agent may be forwarded to the target.
    pub fn agent_forward(self, profile_value: bool) -> bool {
        match self {
            Self::User => profile_value,
            Self::Mcp => false,
        }
    }

    /// Whether sudo SFTP elevation may be used on this connection.
    pub fn sftp_sudo(self, profile_value: bool) -> bool {
        match self {
            Self::User => profile_value,
            Self::Mcp => false,
        }
    }
}
