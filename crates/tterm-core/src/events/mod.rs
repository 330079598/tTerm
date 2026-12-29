//! Typed business events and delivery interfaces shared by the Tauri and GPUI clients.

pub mod background;
pub mod launch_dir;
pub mod mcp;
pub mod notification;
pub mod proxy;
pub mod serial;
pub mod session_log;
pub mod sftp;
pub mod ssh;
pub mod terminal;
pub mod tunnel;
pub mod zmodem;

use background::BackgroundEvent;
use launch_dir::LaunchDirEvent;
use notification::NotificationEvent;
use serial::SerialEvent;
use session_log::SessionLogEvent;
use sftp::SftpEvent;
use ssh::SshEvent;
use terminal::TerminalEvent;
use tunnel::TunnelEvent;
use zmodem::ZmodemEvent;

/// A business event emitted by a core service.
#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    /// Local proxy execution approval.
    Proxy(proxy::ProxyEvent),
    /// MCP tool-call approval requests.
    Mcp(mcp::McpEvent),
    /// Tunnel state and traffic changed.
    Tunnel(TunnelEvent),
    /// Directories queued for the frontend to open.
    LaunchDir(LaunchDirEvent),
    /// Activation of a desktop notification and its optional tab.
    Notification(NotificationEvent),
    /// Terminal working directory updates.
    Terminal(TerminalEvent),
    /// Session logging state and errors.
    SessionLog(SessionLogEvent),
    /// Serial file transfer lifecycle updates.
    Serial(SerialEvent),
    /// ZMODEM send requests and transfer lifecycle updates.
    Zmodem(ZmodemEvent),
    /// Close and quit coordination and tray menu requests.
    Background(BackgroundEvent),
    /// SSH connection progress and remote operating system reports.
    Ssh(SshEvent),
    /// SFTP transfers and external edits.
    Sftp(SftpEvent),
}

/// The logical delivery scope of an event.
///
/// `Default` preserves `AppHandle::emit`, while `Any` preserves
/// `AppHandle::emit_to(EventTarget::any(), ...)` for events that are routed to
/// every webview. The Tauri adapter owns the concrete target type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventTarget {
    Default,
    Any,
}

/// A stable or tab-scoped wire event name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventName {
    Static(&'static str),
    TabScoped {
        prefix: &'static str,
        tab_id: String,
    },
}

impl EventName {
    /// Builds the client event name, including a dynamic tab suffix when one
    /// is part of the event contract.
    pub fn as_string(&self) -> String {
        match self {
            Self::Static(name) => (*name).to_string(),
            Self::TabScoped { prefix, tab_id } => format!("{prefix}-{tab_id}"),
        }
    }
}

impl AppEvent {
    /// Returns the delivery scope required by this event.
    pub fn target(&self) -> EventTarget {
        match self {
            Self::Proxy(event) => event.target(),
            Self::Mcp(event) => event.target(),
            Self::Tunnel(event) => event.target(),
            Self::LaunchDir(event) => event.target(),
            Self::Notification(event) => event.target(),
            Self::Terminal(event) => event.target(),
            Self::SessionLog(event) => event.target(),
            Self::Serial(event) => event.target(),
            Self::Zmodem(event) => event.target(),
            Self::Background(event) => event.target(),
            Self::Ssh(event) => event.target(),
            Self::Sftp(event) => event.target(),
        }
    }

    /// Returns this event's stable or dynamic wire name.
    pub fn name(&self) -> EventName {
        match self {
            Self::Proxy(event) => event.name(),
            Self::Mcp(event) => event.name(),
            Self::Tunnel(event) => event.name(),
            Self::LaunchDir(event) => event.name(),
            Self::Notification(event) => event.name(),
            Self::Terminal(event) => event.name(),
            Self::SessionLog(event) => event.name(),
            Self::Serial(event) => event.name(),
            Self::Zmodem(event) => event.name(),
            Self::Background(event) => event.name(),
            Self::Ssh(event) => event.name(),
            Self::Sftp(event) => event.name(),
        }
    }
}

/// Receives typed business events from core services.
pub trait EventSink: Send + Sync {
    /// Delivers one event and reports adapter failures to the caller.
    fn emit(&self, event: AppEvent) -> Result<(), String>;
}

#[cfg(any(test, feature = "test-support"))]
pub mod recording;
