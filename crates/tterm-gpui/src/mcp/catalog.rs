//! MCP settings, grants and outward host visibility.
//!
//! The catalog is loaded once per backend call so policy changes take effect
//! without restarting the endpoint. Everything below the loader is pure so
//! host visibility and policy input can be tested without a window or vault.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use tterm_core::config::mcp_file::{
    McpCapabilities, McpGrants, McpSettings, load_mcp_grants_in, load_mcp_settings_in,
};
use tterm_core::connections::profile_recents::{RecentProfile, read_recent_profiles};
use tterm_core::db;
use tterm_core::mcp::CapabilityToggles;
use tterm_core::mcp::grants::resolve_host_grant;
use tterm_core::mcp::host_view::{
    HostMetadata, HostSummary, HostViewOptions, filter_hosts, host_summary,
};
use tterm_core::profiles::groups::list_groups;
use tterm_core::profiles::launch::{McpHostRecord, load_mcp_host_records};
use tterm_core::profiles::types::ProfileGroup;

use tterm_mcp::backend::{ConnectionInfo, ToolsContext};
use tterm_mcp::tools::hosts::{
    HostDetail, ListHostsRequest, ListHostsResult, duplicate_host_message, unavailable_host_message,
};

/// The MCP configuration loaded from disk and the profile database.
pub(crate) struct Catalog {
    /// The local MCP settings.
    pub settings: McpSettings,
    /// The local MCP grants.
    pub grants: McpGrants,
    /// Safe summaries of every saved SSH host.
    pub hosts: Vec<McpHostRecord>,
    /// The profile group tree used for grant inheritance.
    pub groups: Vec<ProfileGroup>,
    /// The last connection time in Unix seconds for each profile id.
    pub recent_connected_at: HashMap<String, u64>,
}

/// Converts stored recent-profile entries into Unix-second connection times.
pub(crate) fn recent_connected_at_by_profile(recents: &[RecentProfile]) -> HashMap<String, u64> {
    let mut times = HashMap::new();
    for recent in recents {
        if recent.last_used_at <= 0 {
            continue;
        }
        let Ok(seconds) = u64::try_from(recent.last_used_at / 1000) else {
            continue;
        };
        times
            .entry(recent.profile_id.clone())
            .and_modify(|current: &mut u64| *current = (*current).max(seconds))
            .or_insert(seconds);
    }
    times
}

/// Loads settings, grants, hosts, groups and recent connection times on a
/// blocking worker thread.
pub(crate) fn load_catalog_blocking(config_dir: &Path) -> Result<Catalog, String> {
    let settings = load_mcp_settings_in(config_dir)?;
    let grants = load_mcp_grants_in(config_dir)?;
    let hosts = load_mcp_host_records()?;
    let groups = db::read(list_groups)?;
    // Recent history is best-effort; failing to read it must not hide every
    // host from MCP.
    let recent_connected_at = read_recent_profiles()
        .map(|recents| recent_connected_at_by_profile(&recents))
        .unwrap_or_default();
    Ok(Catalog {
        settings,
        grants,
        hosts,
        groups,
        recent_connected_at,
    })
}

/// Maps configured capability toggles to the policy shape.
pub(crate) fn map_capabilities(capabilities: &McpCapabilities) -> CapabilityToggles {
    CapabilityToggles {
        exec: capabilities.exec,
        sftp: capabilities.sftp,
        sessions: capabilities.sessions,
        tunnels: capabilities.tunnels,
        ui_handoff: capabilities.ui_handoff,
        sudo: capabilities.sudo,
    }
}

fn view_options(catalog: &Catalog, connection: &ConnectionInfo) -> HostViewOptions {
    HostViewOptions {
        capabilities: map_capabilities(&catalog.settings.capabilities),
        global_ceiling: catalog.settings.access_ceiling,
        client_narrowing: connection.narrowing.clone().unwrap_or_default(),
        expose_addresses: catalog.settings.expose_addresses,
        is_remote: connection.is_remote,
    }
}

/// The hosts visible to this connection, with hidden and out-of-group hosts
/// filtered out before any caller can see them.
pub(crate) fn visible_hosts(catalog: &Catalog, connection: &ConnectionInfo) -> Vec<HostSummary> {
    let options = view_options(catalog, connection);
    catalog
        .hosts
        .iter()
        .filter_map(|record| {
            let grant = resolve_host_grant(
                &record.summary.id,
                record.group_id.as_deref(),
                &catalog.groups,
                &catalog.grants,
                catalog.settings.default_access,
            );
            let mut summary =
                host_summary(&record.summary, &grant, &HostMetadata::default(), &options)?;
            summary.allowed_tools.retain(|name| {
                connection.supports_tool(name)
                    && (!catalog.settings.allowed_local_paths.is_empty()
                        || !matches!(
                            name.as_str(),
                            tterm_core::mcp::TOOL_SFTP_UPLOAD | tterm_core::mcp::TOOL_SFTP_DOWNLOAD
                        ))
            });
            Some(summary)
        })
        .collect()
}

/// Recheck the effective host grant at the service boundary, including capability
/// switches, production restrictions and the calling bridge's narrowing.
pub(super) fn require_host_tool(
    catalog: &Catalog,
    connection: &ConnectionInfo,
    host_id: &str,
    tool: &str,
) -> Result<HostSummary, String> {
    if !catalog.settings.enabled {
        return Err("MCP is disabled.".into());
    }
    let host = visible_hosts(catalog, connection)
        .into_iter()
        .find(|h| h.id == host_id)
        .ok_or_else(|| unavailable_host_message(host_id))?;
    if !host.allowed_tools.iter().any(|name| name == tool) {
        return Err(format!(
            "The current MCP permissions do not allow {tool} on this host."
        ));
    }
    Ok(host)
}

/// The ids of every host visible to this connection.
pub(crate) fn visible_host_ids(catalog: &Catalog, connection: &ConnectionInfo) -> HashSet<String> {
    visible_hosts(catalog, connection)
        .into_iter()
        .map(|host| host.id)
        .collect()
}

/// Builds the safe detail view for one visible host summary.
fn host_detail(catalog: &Catalog, summary: HostSummary) -> HostDetail {
    HostDetail {
        last_connected_at: catalog.recent_connected_at.get(&summary.id).copied(),
        summary,
        monitoring_available: true,
    }
}

/// Filters and paginates the granted hosts for `list_hosts`.
pub(crate) fn list_hosts_result(
    catalog: &Catalog,
    connection: &ConnectionInfo,
    request: &ListHostsRequest,
) -> Result<ListHostsResult, String> {
    let hosts = visible_hosts(catalog, connection);
    let filtered = filter_hosts(&hosts, request.query.as_deref(), request.group.as_deref());
    let start = match request.cursor.as_deref() {
        None => 0,
        Some(cursor) => cursor
            .parse::<usize>()
            .map_err(|_| "The cursor is not valid.".to_string())?,
    };
    let total = filtered.len();
    let start = start.min(total);
    let limit = request.limit.max(1) as usize;
    let page: Vec<HostSummary> = filtered.into_iter().skip(start).take(limit).collect();
    let next = start + page.len();
    let next_cursor = (next < total).then(|| next.to_string());
    Ok(ListHostsResult {
        hosts: page,
        next_cursor,
    })
}

/// Resolves one visible host by exact id first and then by unique name.
pub(crate) fn get_host_result(
    catalog: &Catalog,
    connection: &ConnectionInfo,
    selector: &str,
) -> Result<HostDetail, String> {
    let hosts = visible_hosts(catalog, connection);
    if let Some(summary) = hosts.iter().find(|host| host.id == selector) {
        return Ok(host_detail(catalog, summary.clone()));
    }
    let matches: Vec<HostDetail> = hosts
        .iter()
        .filter(|host| host.name == selector)
        .map(|host| host_detail(catalog, host.clone()))
        .collect();
    match matches.len() {
        0 => Err(unavailable_host_message(selector)),
        1 => matches
            .into_iter()
            .next()
            .ok_or_else(|| unavailable_host_message(selector)),
        _ => Err(duplicate_host_message(selector, &matches)),
    }
}

/// Builds the dynamic `tools/list` context for this connection.
pub(crate) fn tools_context(catalog: &Catalog, connection: &ConnectionInfo) -> ToolsContext {
    let capabilities = map_capabilities(&catalog.settings.capabilities);
    let mut allowed_host_tools = Vec::new();
    for host in visible_hosts(catalog, connection) {
        for tool in host.allowed_tools {
            if !allowed_host_tools.contains(&tool) {
                allowed_host_tools.push(tool);
            }
        }
    }
    ToolsContext {
        capabilities,
        allowed_host_tools,
        local_transfers_enabled: !catalog.settings.allowed_local_paths.is_empty(),
    }
}
