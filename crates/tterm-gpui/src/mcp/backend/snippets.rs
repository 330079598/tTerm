//! Saved-command snippets for the GPUI MCP backend.

use std::collections::HashSet;

use tterm_core::command_library::repository::list_commands;
use tterm_core::mcp::TOOL_RUN_SNIPPET;
use tterm_core::mcp::redact::redact_text;
use tterm_core::remote_exec::ExecRequest;
use tterm_mcp::backend::{CancelToken, ConnectionInfo};
use tterm_mcp::tools::exec::ExecToolResult;
use tterm_mcp::tools::hosts::unavailable_host_message;
use tterm_mcp::tools::snippets::{
    SnippetExecRequest, SnippetRecord, filter_snippets_for_host, resolve_snippet_for_host,
    unavailable_snippet_message, visible_snippet_records,
};

use super::super::catalog::{load_catalog_blocking, visible_host_ids, visible_hosts};
use super::GpuiMcpBackend;

impl GpuiMcpBackend {
    pub(super) async fn visible_snippets(
        &self,
        connection: &ConnectionInfo,
    ) -> Result<Vec<SnippetRecord>, String> {
        let config_dir = self.services.shared.paths.config_dir.clone();
        let connection = connection.clone();
        tterm_core::core::blocking::run_blocking(move || {
            let catalog = load_catalog_blocking(&config_dir)?;
            if !catalog.settings.enabled {
                return Ok(Vec::new());
            }
            let visible_ids = visible_host_ids(&catalog, &connection);
            let commands = tterm_core::db::read(list_commands)?;
            Ok(visible_snippet_records(
                &commands,
                &catalog.settings.mcp_enabled_snippets,
                &visible_ids,
            ))
        })
        .await
    }

    pub(super) async fn run_snippet_request(
        &self,
        request: SnippetExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let config_dir = self.services.shared.paths.config_dir.clone();
        let connection = connection.clone();
        let check = request.clone();
        let (host, limits) = tterm_core::core::blocking::run_blocking(move || {
            let catalog = load_catalog_blocking(&config_dir)?;
            if !catalog.settings.enabled {
                return Err(
                    "MCP is disabled. Ask the user to turn it on in the AI access settings."
                        .to_string(),
                );
            }
            if !catalog.settings.capabilities.exec {
                return Err(
                    "This MCP capability is turned off in the AI access settings.".to_string(),
                );
            }
            let host = visible_hosts(&catalog, &connection)
                .into_iter()
                .find(|host| host.id == check.host_id)
                .ok_or_else(|| unavailable_host_message(&check.host_id))?;
            if !host
                .allowed_tools
                .iter()
                .any(|tool| tool == TOOL_RUN_SNIPPET)
            {
                return Err("This host does not allow running snippets.".to_string());
            }
            let visible_ids: HashSet<String> = visible_host_ids(&catalog, &connection);
            let commands = tterm_core::db::read(list_commands)?;
            let records = visible_snippet_records(
                &commands,
                &catalog.settings.mcp_enabled_snippets,
                &visible_ids,
            );
            let candidates = filter_snippets_for_host(records, &check.host_id);
            let record = resolve_snippet_for_host(candidates, &check.host_id, &check.snippet_id)
                .map_err(|_| unavailable_snippet_message(&check.selector))?;
            if record.id != check.snippet_id {
                return Err(unavailable_snippet_message(&check.selector));
            }
            Ok((
                tterm_mcp::tools::HostRef {
                    id: host.id,
                    name: host.name,
                },
                catalog.settings.limits,
            ))
        })
        .await?;
        let exec_request = ExecRequest {
            host_id: request.host_id.clone(),
            command: request.command.clone(),
            cwd: request.cwd,
            timeout_secs: Some(request.timeout_secs),
            max_output_bytes: Some(request.max_output_bytes),
            stdin: None,
            sudo: false,
            policy_max_output_bytes: Some(limits.max_output_bytes),
            max_concurrent_per_host: Some(limits.max_concurrent_per_host),
        };
        let outcome = self.exec.run(exec_request, cancel.watch_receiver()).await?;
        let mut result = ExecToolResult::from_outcome(host, outcome);
        let secrets = self.secret_values().await;
        result.stdout = redact_text(&result.stdout, &secrets);
        result.stderr = redact_text(&result.stderr, &secrets);
        let snippet_id = request.snippet_id;
        let _ = tterm_core::core::blocking::run_blocking(move || {
            let repository = tterm_core::command_library::repository::CommandRepository::new(
                tterm_core::db::get()?,
            );
            repository.record_use(&snippet_id, tterm_core::ssh::store::now_unix_ms())?;
            Ok::<(), String>(())
        })
        .await;
        Ok(result)
    }
}
