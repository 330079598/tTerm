//! Snippet behavior and configuration helpers for `FakeBackend`.

use std::collections::HashSet;

use tterm_core::command_library::models::SavedCommand;
use tterm_core::mcp::TOOL_RUN_SNIPPET;
use tterm_core::remote_exec::ExecRequest;

use super::support::handle_run_command;
use super::{FakeBackend, lock};
use crate::backend::{CancelToken, ConnectionInfo};
use crate::tools::exec::ExecToolResult;
use crate::tools::hosts::unavailable_host_message;
use crate::tools::snippets::{
    SnippetExecRequest, SnippetRecord, filter_snippets_for_host, resolve_snippet_for_host,
    unavailable_snippet_message, visible_snippet_records,
};

/// Saved commands and the local MCP mark held by `FakeBackend`.
#[derive(Default)]
pub(super) struct SnippetState {
    commands: Vec<SavedCommand>,
    enabled_ids: Vec<String>,
    uses: Vec<String>,
}

impl FakeBackend {
    /// Adds one saved command to the fake command library.
    pub fn add_snippet(&self, command: SavedCommand) {
        lock(&self.inner.state).snippets.commands.push(command);
    }

    /// Replaces the command ids marked available to MCP.
    pub fn set_enabled_snippets(&self, ids: Vec<String>) {
        lock(&self.inner.state).snippets.enabled_ids = ids;
    }

    /// The snippet ids whose use was recorded.
    pub fn snippet_uses(&self) -> Vec<String> {
        lock(&self.inner.state).snippets.uses.clone()
    }

    pub(super) fn handle_list_snippets(&self, connection: &ConnectionInfo) -> Vec<SnippetRecord> {
        let visible_ids: HashSet<String> = self
            .visible_hosts(connection)
            .into_iter()
            .map(|host| host.summary.id)
            .collect();
        let state = lock(&self.inner.state);
        visible_snippet_records(
            &state.snippets.commands,
            &state.snippets.enabled_ids,
            &visible_ids,
        )
    }

    pub(super) async fn handle_run_snippet(
        &self,
        request: SnippetExecRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<ExecToolResult, String> {
        let visible_hosts = self.visible_hosts(connection);
        let host = visible_hosts
            .iter()
            .find(|host| host.summary.id == request.host_id)
            .cloned()
            .ok_or_else(|| unavailable_host_message(&request.host_id))?;
        let capabilities = lock(&self.inner.state).capabilities;
        if !capabilities.exec {
            return Err("This MCP capability is turned off in the AI access settings.".to_string());
        }
        if !host
            .summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_RUN_SNIPPET)
        {
            return Err("This host does not allow running snippets.".to_string());
        }
        let visible_ids: HashSet<String> = visible_hosts
            .iter()
            .map(|host| host.summary.id.clone())
            .collect();
        let records = {
            let state = lock(&self.inner.state);
            visible_snippet_records(
                &state.snippets.commands,
                &state.snippets.enabled_ids,
                &visible_ids,
            )
        };
        let candidates = filter_snippets_for_host(records, &request.host_id);
        let record = resolve_snippet_for_host(candidates, &request.host_id, &request.snippet_id)
            .map_err(|_| unavailable_snippet_message(&request.selector))?;
        if record.id != request.snippet_id {
            return Err(unavailable_snippet_message(&request.selector));
        }
        let result = handle_run_command(
            self,
            ExecRequest {
                host_id: request.host_id.clone(),
                command: request.command,
                cwd: request.cwd,
                timeout_secs: Some(request.timeout_secs),
                max_output_bytes: Some(request.max_output_bytes),
                stdin: None,
                sudo: false,
                ..ExecRequest::default()
            },
            cancel,
        )
        .await?;
        lock(&self.inner.state)
            .snippets
            .uses
            .push(request.snippet_id);
        Ok(result)
    }
}
