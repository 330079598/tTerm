//! Connection features shared by the launcher, live tabs and backend.
use super::ConnectionType;

/// Features a transport can provide before user preferences are applied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConnectionCapabilities {
    /// Can start a shell with integration and startup commands.
    pub shell: bool,
    /// Can reopen the same target after disconnecting.
    pub reconnect: bool,
    /// Can open an SFTP channel.
    pub sftp: bool,
    /// Can query the remote server over a second channel.
    pub monitor: bool,
    /// Supports in-band file transfer.
    pub zmodem: bool,
    /// Can send terminal size changes to the peer.
    pub resize: bool,
}

impl ConnectionType {
    /// The stable name stored in profiles and workspaces.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Serial => "serial",
            Self::Ssh => "ssh",
            Self::Telnet => "telnet",
            Self::RawTcp => "tcp",
        }
    }

    /// Parses a persisted kind without guessing a shell for unknown protocols.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "terminal" => Some(Self::Terminal),
            "serial" => Some(Self::Serial),
            "ssh" => Some(Self::Ssh),
            "telnet" => Some(Self::Telnet),
            "tcp" => Some(Self::RawTcp),
            _ => None,
        }
    }

    /// The protocols sharing a plain TCP socket.
    pub fn is_plain_tcp(self) -> bool {
        matches!(self, Self::Telnet | Self::RawTcp)
    }

    /// The features available to a session of this kind.
    pub fn capabilities(self) -> ConnectionCapabilities {
        ConnectionCapabilities {
            shell: matches!(self, Self::Terminal | Self::Ssh),
            reconnect: self != Self::Terminal,
            sftp: self == Self::Ssh,
            monitor: self == Self::Ssh,
            zmodem: matches!(self, Self::Terminal | Self::Serial | Self::Ssh),
            resize: matches!(self, Self::Terminal | Self::Ssh | Self::Telnet),
        }
    }
}
