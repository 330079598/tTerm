//! Retention cleanup for the MCP audit log.

use rusqlite::{Connection, params};

use super::DAY_MS;

/// Deletes audit records older than `retention_days` before `now_ms`.
///
/// A retention of `0` disables cleanup and deletes nothing.
pub fn cleanup(connection: &Connection, retention_days: u32, now_ms: i64) -> Result<usize, String> {
    if retention_days == 0 {
        return Ok(0);
    }
    let window_ms = i64::from(retention_days).saturating_mul(DAY_MS);
    let cutoff_ms = now_ms.saturating_sub(window_ms);
    connection
        .execute(
            "DELETE FROM mcp_audit_logs WHERE created_at_ms < ?1",
            params![cutoff_ms],
        )
        .map_err(|error| format!("Failed to clean up the MCP audit records: {error}"))
}
