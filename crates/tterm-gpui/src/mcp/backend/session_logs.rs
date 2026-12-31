//! Historical session log visibility, search and redaction.
//!
//! Log visibility is checked per session against saved hosts so a hidden host
//! cannot leak through a matching profile name or endpoint, and every returned
//! line is redacted before it reaches the agent.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tterm_core::core::blocking::run_blocking;
use tterm_core::mcp::redact::redact_text;
use tterm_core::profiles::launch::McpHostRecord;
use tterm_core::session_log::library::LogSession;
use tterm_core::session_log::search::{
    SessionLogSearchOutcome, SessionLogSearchRequest, search_session_logs_in,
};
use tterm_mcp::backend::{CancelToken, ConnectionInfo};
use tterm_mcp::tools::hosts::unavailable_host_message;
use tterm_mcp::tools::session_logs::{SearchSessionLogsRequest, SearchSessionLogsResult};

use super::GpuiMcpBackend;
use crate::mcp::catalog::{Catalog, visible_host_ids};

/// Whether one historical log session is visible to this MCP connection.
pub(crate) fn log_session_is_visible(
    session: &LogSession,
    catalog: &Catalog,
    connection: &ConnectionInfo,
    target_host_id: Option<&str>,
) -> bool {
    if session.session_type() != "ssh" {
        if target_host_id.is_some() {
            return false;
        }
        return catalog.settings.local_sessions_visible;
    }

    let visible_ids = visible_host_ids(catalog, connection);
    let mut matched_ids = Vec::new();
    for record in &catalog.hosts {
        if !record_matches_session(record, session) {
            continue;
        }
        // Any hidden saved host that matches this log makes the whole log
        // unavailable, so a same-name or same-endpoint collision cannot leak it.
        if !visible_ids.contains(&record.summary.id) {
            return false;
        }
        matched_ids.push(record.summary.id.as_str());
    }
    match target_host_id {
        Some(target) => visible_ids.contains(target) && matched_ids.contains(&target),
        None => matched_ids.iter().any(|id| visible_ids.contains(*id)),
    }
}

fn record_matches_session(record: &McpHostRecord, session: &LogSession) -> bool {
    if record.summary.name == session.profile() {
        return true;
    }
    let address = record.summary.host.as_deref().map(str::trim).unwrap_or("");
    let session_host = session.host().trim();
    if address.is_empty() || session_host.is_empty() || address != session_host {
        return false;
    }
    let session_port = session.port();
    if session_port == 0 || record.summary.port != Some(session_port) {
        return false;
    }
    let username = record
        .summary
        .username
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    let session_username = session.username().trim();
    !username.is_empty() && username == session_username
}

/// Redacts saved credentials from every returned line and context line.
pub(crate) fn redact_search_outcome(outcome: &mut SessionLogSearchOutcome, secrets: &[String]) {
    for item in &mut outcome.matches {
        item.line = redact_text(&item.line, secrets);
        for line in &mut item.before {
            *line = redact_text(line, secrets);
        }
        for line in &mut item.after {
            *line = redact_text(line, secrets);
        }
    }
}

fn resolve_log_directory() -> Result<PathBuf, String> {
    let config = tterm_core::config::load_config_file()?;
    let configured = config.terminal_log_directory.trim();
    if configured.is_empty() {
        Ok(tterm_core::config::paths::get_config_path()?.join("logs"))
    } else {
        Ok(PathBuf::from(configured))
    }
}

impl GpuiMcpBackend {
    /// Searches visible historical session logs and redacts saved secrets.
    pub(super) async fn search_session_logs_call(
        &self,
        request: SearchSessionLogsRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<SearchSessionLogsResult, String> {
        let catalog = self.load_catalog().await?;
        if !catalog.settings.enabled || !catalog.settings.capabilities.sessions {
            return Err("MCP session access is disabled.".into());
        }
        if let Some(host_id) = request.host_id.as_deref() {
            let visible = visible_host_ids(&catalog, connection);
            if !visible.contains(host_id) {
                return Err(unavailable_host_message(host_id));
            }
        }
        let target_host_id = request.host_id.clone();
        let core_request = SessionLogSearchRequest {
            query: request.query,
            case_sensitive: request.case_sensitive,
            session_id: request.session_id,
            max_matches: request.max_matches,
            context_lines: request.context_lines,
        };
        let cancelled = Arc::new(AtomicBool::new(cancel.is_cancelled()));
        let watcher_flag = Arc::clone(&cancelled);
        let watcher_token = cancel.clone();
        let watcher = tokio::spawn(async move {
            watcher_token.cancelled().await;
            watcher_flag.store(true, Ordering::Relaxed);
        });
        let connection = connection.clone();
        let search = run_blocking(move || {
            let log_dir = resolve_log_directory()?;
            search_session_logs_in(
                &log_dir,
                &core_request,
                |session| {
                    log_session_is_visible(
                        session,
                        &catalog,
                        &connection,
                        target_host_id.as_deref(),
                    )
                },
                &cancelled,
            )
        })
        .await;
        watcher.abort();
        let mut outcome = search?;
        let secrets = self.secret_values().await;
        redact_search_outcome(&mut outcome, &secrets);
        Ok(SearchSessionLogsResult {
            matches: outcome.matches,
            searched_sessions: outcome.searched_sessions,
            truncated: outcome.truncated,
        })
    }
}
