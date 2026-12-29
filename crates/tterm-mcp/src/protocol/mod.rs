//! MCP protocol versions, JSON-RPC 2.0 messages and MCP message helpers.

/// The newest stable protocol revision, which uses the modern `_meta` era.
pub const PROTOCOL_VERSION_MODERN: &str = "2026-07-28";
/// The newest legacy handshake revision.
pub const PROTOCOL_VERSION_2025_11_25: &str = "2025-11-25";
/// The revision that introduced `structuredContent` and `outputSchema`.
pub const PROTOCOL_VERSION_2025_06_18: &str = "2025-06-18";
/// An older legacy revision still accepted on `initialize`.
pub const PROTOCOL_VERSION_2025_03_26: &str = "2025-03-26";
/// The oldest legacy revision still accepted on `initialize`.
pub const PROTOCOL_VERSION_2024_11_05: &str = "2024-11-05";

/// Every protocol version this server supports, newest first.
pub const SUPPORTED_VERSIONS: [&str; 5] = [
    PROTOCOL_VERSION_MODERN,
    PROTOCOL_VERSION_2025_11_25,
    PROTOCOL_VERSION_2025_06_18,
    PROTOCOL_VERSION_2025_03_26,
    PROTOCOL_VERSION_2024_11_05,
];

/// The supported modern-era versions.
pub const SUPPORTED_MODERN_VERSIONS: [&str; 1] = [PROTOCOL_VERSION_MODERN];

/// The supported legacy handshake versions, newest first.
pub const SUPPORTED_LEGACY_VERSIONS: [&str; 4] = [
    PROTOCOL_VERSION_2025_11_25,
    PROTOCOL_VERSION_2025_06_18,
    PROTOCOL_VERSION_2025_03_26,
    PROTOCOL_VERSION_2024_11_05,
];

/// The newest legacy version, returned when a legacy client asks for an
/// unsupported one.
pub const LATEST_LEGACY_VERSION: &str = PROTOCOL_VERSION_2025_11_25;

/// Largest accepted newline-delimited message in bytes.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

pub mod jsonrpc;
pub mod messages;

#[cfg(test)]
mod tests;
