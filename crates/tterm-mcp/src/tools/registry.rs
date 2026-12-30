//! The advertised tool list, its dynamic filtering and tool classes.

use tterm_core::mcp::{
    TOOL_CANCEL_JOB, TOOL_CURRENT_CONTEXT, TOOL_FOCUS_SESSION, TOOL_GET_HOST, TOOL_GET_JOB,
    TOOL_HOST_METRICS, TOOL_LIST_HOSTS, TOOL_LIST_SESSIONS, TOOL_LIST_SNIPPETS, TOOL_LIST_TUNNELS,
    TOOL_OPEN_MONITOR, TOOL_OPEN_SESSION, TOOL_OPEN_SFTP_PATH, TOOL_READ_SESSION, TOOL_RUN_COMMAND,
    TOOL_RUN_COMMAND_MANY, TOOL_RUN_SNIPPET, TOOL_SEARCH_SESSION_LOGS, TOOL_SEND_TO_SESSION,
    TOOL_SFTP_DOWNLOAD, TOOL_SFTP_LIST, TOOL_SFTP_MKDIR, TOOL_SFTP_READ, TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME, TOOL_SFTP_STAT, TOOL_SFTP_UPLOAD, TOOL_SFTP_WRITE, TOOL_STAGE_COMMAND,
    TOOL_START_JOB, TOOL_START_TUNNEL, TOOL_STOP_TUNNEL, ToolClass,
};

use super::ToolSpec;
use super::{
    exec, exec_many, handoff, hosts, jobs, metrics, session_logs, sessions, sftp, sftp_transfer,
    sftp_write, snippets, tunnels,
};
use crate::backend::ToolsContext;

/// Returns every available tool specification in design order.
pub fn static_tool_specs() -> Vec<ToolSpec> {
    vec![
        hosts::list_hosts_spec(),
        hosts::get_host_spec(),
        exec::run_command_spec(),
        jobs::start_job_spec(),
        jobs::get_job_spec(),
        jobs::cancel_job_spec(),
        sessions::list_sessions_spec(),
        sessions::read_session_spec(),
        sftp::sftp_list_spec(),
        sftp::sftp_stat_spec(),
        sftp::sftp_read_spec(),
        sftp_write::sftp_write_spec(),
        sftp_write::sftp_mkdir_spec(),
        sftp_write::sftp_remove_spec(),
        sftp_write::sftp_rename_spec(),
        sftp_transfer::sftp_download_spec(),
        sftp_transfer::sftp_upload_spec(),
        tunnels::start_tunnel_spec(),
        tunnels::stop_tunnel_spec(),
        metrics::host_metrics_spec(),
        tunnels::list_tunnels_spec(),
        tunnels::current_context_spec(),
        handoff::open_session_spec(),
        handoff::stage_command_spec(),
        handoff::open_sftp_path_spec(),
        handoff::focus_session_spec(),
        handoff::open_monitor_spec(),
        sessions::send_to_session_spec(),
        snippets::list_snippets_spec(),
        snippets::run_snippet_spec(),
        exec_many::run_command_many_spec(),
        session_logs::search_session_logs_spec(),
    ]
}

/// Filters the tool list by capability toggles and visible-host tools.
///
/// Inventory tools that need no host stay listed while their capability
/// domain is on; host-scoped tools stay listed only when at least one visible
/// host allows them.
pub fn visible_tool_specs(context: &ToolsContext) -> Vec<ToolSpec> {
    static_tool_specs()
        .into_iter()
        .filter(|spec| {
            if !context.capabilities.allows_tool(spec.name) {
                return false;
            }
            if !context.local_transfers_enabled
                && matches!(spec.name, TOOL_SFTP_DOWNLOAD | TOOL_SFTP_UPLOAD)
            {
                return false;
            }
            if spec.host_scoped {
                context
                    .allowed_host_tools
                    .iter()
                    .any(|tool| tool == spec.name)
            } else {
                true
            }
        })
        .collect()
}

/// Returns the internal authorization class of a known tool name.
pub fn tool_class(tool_name: &str) -> Option<ToolClass> {
    match tool_name {
        TOOL_LIST_HOSTS | TOOL_GET_HOST | TOOL_LIST_SESSIONS | TOOL_LIST_TUNNELS
        | TOOL_CURRENT_CONTEXT => Some(ToolClass::Inventory),
        TOOL_SFTP_LIST | TOOL_SFTP_STAT | TOOL_SFTP_READ | TOOL_HOST_METRICS
        | TOOL_LIST_SNIPPETS => Some(ToolClass::Read),
        TOOL_SFTP_WRITE | TOOL_SFTP_MKDIR | TOOL_SFTP_REMOVE | TOOL_SFTP_RENAME
        | TOOL_SFTP_DOWNLOAD | TOOL_SFTP_UPLOAD | TOOL_START_TUNNEL | TOOL_STOP_TUNNEL => {
            Some(ToolClass::Write)
        }
        TOOL_RUN_COMMAND
        | TOOL_RUN_COMMAND_MANY
        | TOOL_RUN_SNIPPET
        | TOOL_START_JOB
        | TOOL_GET_JOB
        | TOOL_CANCEL_JOB => Some(ToolClass::Exec),
        TOOL_READ_SESSION | TOOL_SEARCH_SESSION_LOGS => Some(ToolClass::SessionRead),
        TOOL_OPEN_SESSION | TOOL_STAGE_COMMAND | TOOL_OPEN_SFTP_PATH | TOOL_FOCUS_SESSION
        | TOOL_OPEN_MONITOR => Some(ToolClass::UiHandoff),
        TOOL_SEND_TO_SESSION => Some(ToolClass::SessionWrite),
        _ => None,
    }
}
