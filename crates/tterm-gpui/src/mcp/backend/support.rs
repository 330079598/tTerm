//! Shared catalog, credential and clock helpers for the GPUI MCP backend.

use std::time::{SystemTime, UNIX_EPOCH};

use tterm_core::core::blocking::run_blocking;
use tterm_core::mcp::audit::AuditRecordInput;
use tterm_core::mcp::redact::redact_text;
use tterm_core::ssh::secret_store::types::SecretStoreState;

use super::GpuiMcpBackend;
use crate::mcp::audit;
use crate::mcp::catalog::{Catalog, load_catalog_blocking};

impl GpuiMcpBackend {
    /// Loads the MCP policy catalog on a blocking worker.
    pub(super) async fn load_catalog(&self) -> Result<Catalog, String> {
        let config_dir = self.services.shared.paths.config_dir.clone();
        run_blocking(move || load_catalog_blocking(&config_dir)).await
    }

    /// Reads every saved credential for redaction on a blocking worker.
    pub(super) async fn secret_values(&self) -> Vec<String> {
        let state = self.services.shared.secrets.clone();
        run_blocking(move || collect_secret_values(&state))
            .await
            .unwrap_or_default()
    }

    /// Redacts saved credentials from one complete text.
    pub(super) async fn redact_text(&self, text: &str) -> String {
        let secrets = self.secret_values().await;
        redact_text(text, &secrets)
    }

    /// Persists one audit record off the UI thread.
    pub(super) async fn record_audit_call(&self, record: AuditRecordInput) {
        let config_dir = self.services.shared.paths.config_dir.clone();
        let _ = run_blocking(move || {
            audit::store_record(&config_dir, record);
            Ok::<(), String>(())
        })
        .await;
    }
}

fn collect_secret_values(state: &SecretStoreState) -> Result<Vec<String>, String> {
    let keys = state.saved_keys()?;
    let mut values = Vec::new();
    for key in keys {
        // A locked vault returns no password for every key, so redaction is
        // skipped while the text still reaches the agent.
        if let Ok(Some(value)) = state.get_password(&key)
            && !value.is_empty()
        {
            values.push(value);
        }
    }
    Ok(values)
}

/// The current Unix time in seconds, clamped to zero before the epoch.
pub(super) fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
