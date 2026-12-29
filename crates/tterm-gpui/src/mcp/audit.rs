//! Blocking audit persistence for the GPUI MCP backend.
//!
//! Callers run these functions on a blocking worker so database writes never
//! contend with UI reads on the application thread.

use std::path::Path;

use tterm_core::config::mcp_file::load_mcp_settings_in;
use tterm_core::db;
use tterm_core::mcp::audit::retention::cleanup;
use tterm_core::mcp::audit::store::insert;
use tterm_core::mcp::audit::{AuditRecordInput, build_record};
use tterm_core::ssh::store::now_unix_ms;

/// Builds and stores one audit record, then applies retention cleanup.
pub(crate) fn store_record(config_dir: &Path, input: AuditRecordInput) {
    let settings = load_mcp_settings_in(config_dir).unwrap_or_default();
    let record = build_record(&input, settings.audit.store_output_prefix_bytes);
    let _ = db::write(|transaction| insert(transaction, &record));
    let _ =
        db::write(|transaction| cleanup(transaction, settings.audit.retention_days, now_unix_ms()));
}

/// Deletes audit rows older than the saved retention window.
pub(crate) fn cleanup_for_config(config_dir: &Path) -> Result<usize, String> {
    let settings = load_mcp_settings_in(config_dir)?;
    db::write(|transaction| cleanup(transaction, settings.audit.retention_days, now_unix_ms()))
}
