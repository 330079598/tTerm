//! Outward-facing host summaries and filtering.
//!
//! `HostSummary` is deliberately a separate struct with every field listed
//! explicitly. It is never built by flattening `SavedProfile`, so credential
//! fields, private key paths, login scripts and jump-host addresses cannot
//! leak into JSON returned to an agent.

use super::policy;
use super::{
    CapabilityToggles, ClientNarrowing, HostGrant, McpAccessLevel, TOOL_CANCEL_JOB,
    TOOL_FOCUS_SESSION, TOOL_GET_HOST, TOOL_GET_JOB, TOOL_HOST_METRICS, TOOL_OPEN_MONITOR,
    TOOL_OPEN_SESSION, TOOL_OPEN_SFTP_PATH, TOOL_READ_SESSION, TOOL_RUN_COMMAND,
    TOOL_RUN_COMMAND_MANY, TOOL_RUN_SNIPPET, TOOL_SEARCH_SESSION_LOGS, TOOL_SEND_TO_SESSION,
    TOOL_SFTP_DOWNLOAD, TOOL_SFTP_LIST, TOOL_SFTP_MKDIR, TOOL_SFTP_READ, TOOL_SFTP_REMOVE,
    TOOL_SFTP_RENAME, TOOL_SFTP_STAT, TOOL_SFTP_UPLOAD, TOOL_SFTP_WRITE, TOOL_STAGE_COMMAND,
    TOOL_START_JOB, TOOL_START_TUNNEL, TOOL_STOP_TUNNEL, ToolClass,
};
use crate::profiles::launch::SavedSshProfileSummary;
use serde::{Deserialize, Serialize};

/// The safe projection of a saved host returned to MCP clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSummary {
    /// The profile id.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The normalized group path, such as `prod/web`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_path: Option<String>,
    /// The host name or address, omitted when addresses are hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// The SSH port.
    pub port: u16,
    /// The login user, omitted when addresses are hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The detected remote distribution, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distro: Option<String>,
    /// How many jump hosts are used, never their addresses.
    pub via_jump_hosts: usize,
    /// Whether the connection goes through a proxy.
    pub via_proxy: bool,
    /// The effective access level after every cap.
    pub access: McpAccessLevel,
    /// The tools this host allows under the effective access and toggles.
    pub allowed_tools: Vec<String>,
}

/// Extra host attributes not carried by `SavedSshProfileSummary`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostMetadata {
    /// The detected remote distribution, when known.
    pub distro: Option<String>,
    /// Whether the profile connects through a proxy.
    pub via_proxy: bool,
}

/// Caps and toggles applied when building a host summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostViewOptions {
    /// Global capability-domain toggles.
    pub capabilities: CapabilityToggles,
    /// The global access ceiling.
    pub global_ceiling: McpAccessLevel,
    /// Client-side narrowing for this connection.
    pub client_narrowing: ClientNarrowing,
    /// Whether addresses and usernames may be returned.
    pub expose_addresses: bool,
    /// Whether the connection is remote and subject to remote hard limits.
    pub is_remote: bool,
}

impl Default for HostViewOptions {
    fn default() -> Self {
        Self {
            capabilities: CapabilityToggles::default(),
            global_ceiling: McpAccessLevel::FullyTrusted,
            client_narrowing: ClientNarrowing::default(),
            expose_addresses: true,
            is_remote: false,
        }
    }
}

const HOST_TOOLS: [(&str, ToolClass); 27] = [
    (TOOL_RUN_COMMAND, ToolClass::Exec),
    (TOOL_RUN_COMMAND_MANY, ToolClass::Exec),
    (TOOL_RUN_SNIPPET, ToolClass::Exec),
    (TOOL_START_JOB, ToolClass::Exec),
    (TOOL_GET_JOB, ToolClass::Exec),
    (TOOL_CANCEL_JOB, ToolClass::Exec),
    (TOOL_READ_SESSION, ToolClass::SessionRead),
    (TOOL_SEARCH_SESSION_LOGS, ToolClass::SessionRead),
    (TOOL_SEND_TO_SESSION, ToolClass::SessionWrite),
    (TOOL_SFTP_LIST, ToolClass::Read),
    (TOOL_SFTP_STAT, ToolClass::Read),
    (TOOL_SFTP_READ, ToolClass::Read),
    (TOOL_SFTP_WRITE, ToolClass::Write),
    (TOOL_SFTP_MKDIR, ToolClass::Write),
    (TOOL_SFTP_REMOVE, ToolClass::Write),
    (TOOL_SFTP_RENAME, ToolClass::Write),
    (TOOL_SFTP_DOWNLOAD, ToolClass::Write),
    (TOOL_SFTP_UPLOAD, ToolClass::Write),
    (TOOL_START_TUNNEL, ToolClass::Write),
    (TOOL_STOP_TUNNEL, ToolClass::Write),
    (TOOL_HOST_METRICS, ToolClass::Read),
    (TOOL_GET_HOST, ToolClass::Inventory),
    (TOOL_OPEN_SESSION, ToolClass::UiHandoff),
    (TOOL_STAGE_COMMAND, ToolClass::UiHandoff),
    (TOOL_OPEN_SFTP_PATH, ToolClass::UiHandoff),
    (TOOL_FOCUS_SESSION, ToolClass::UiHandoff),
    (TOOL_OPEN_MONITOR, ToolClass::UiHandoff),
];

/// Builds the outward summary for one host, or `None` when it must stay hidden.
pub fn host_summary(
    profile: &SavedSshProfileSummary,
    grant: &HostGrant,
    metadata: &HostMetadata,
    options: &HostViewOptions,
) -> Option<HostSummary> {
    if options.is_remote && grant.protected {
        return None;
    }
    if !narrowing_allows_host(profile.group_path.as_deref(), &options.client_narrowing) {
        return None;
    }
    let mut access = policy::effective_level(
        grant.access,
        options.global_ceiling,
        &options.client_narrowing,
        grant.protected,
    );
    if options.is_remote {
        access = access.capped_at(policy::REMOTE_CAP);
    }
    if access.is_hidden() {
        return None;
    }
    let jump_hosts = if profile
        .use_jump_host
        .unwrap_or(!profile.jump_hosts.is_empty())
    {
        profile.jump_hosts.len()
    } else {
        0
    };
    let (address, username) = if options.expose_addresses {
        (profile.host.clone(), profile.username.clone())
    } else {
        (None, None)
    };
    let mut tools = allowed_tools(access, &options.capabilities);
    if options.is_remote {
        tools.retain(|tool| tool != TOOL_SEND_TO_SESSION);
    }
    Some(HostSummary {
        id: profile.id.clone(),
        name: profile.name.clone(),
        group_path: profile
            .group_path
            .as_deref()
            .map(normalize_group_path)
            .filter(|path| !path.is_empty()),
        address,
        port: profile.port.unwrap_or(22),
        username,
        distro: metadata.distro.clone(),
        via_jump_hosts: jump_hosts,
        via_proxy: metadata.via_proxy,
        access,
        allowed_tools: tools,
    })
}

/// The host-scoped tools allowed at an access level under the given toggles.
pub fn allowed_tools(access: McpAccessLevel, capabilities: &CapabilityToggles) -> Vec<String> {
    HOST_TOOLS
        .iter()
        .filter(|(tool_name, tool_class)| {
            capabilities.allows_tool(tool_name) && policy::permits(access, *tool_class)
        })
        .map(|(tool_name, _)| (*tool_name).to_string())
        .collect()
}

/// Normalizes a group path so `prod / web` and `prod/web` compare equal.
pub fn normalize_group_path(path: &str) -> String {
    path.split('/')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether a host group path matches a filter group path.
///
/// The match is on normalized segments and includes nested groups, so a filter
/// of `prod` also matches `prod/web`.
pub fn group_path_matches(host_group_path: Option<&str>, filter: &str) -> bool {
    let filter = normalize_group_path(filter);
    if filter.is_empty() {
        return true;
    }
    let Some(host_group_path) = host_group_path else {
        return false;
    };
    let host_group_path = normalize_group_path(host_group_path);
    host_group_path == filter || host_group_path.starts_with(&format!("{filter}/"))
}

fn narrowing_allows_host(group_path: Option<&str>, narrowing: &ClientNarrowing) -> bool {
    narrowing.groups.is_empty()
        || narrowing
            .groups
            .iter()
            .any(|group| group_path_matches(group_path, group))
}

/// Filters visible hosts by a query string and a group path.
///
/// Hidden hosts are filtered out defensively even if a caller built a summary
/// by hand, and the group filter uses normalized separators.
pub fn filter_hosts(
    hosts: &[HostSummary],
    query: Option<&str>,
    group: Option<&str>,
) -> Vec<HostSummary> {
    let query = query
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_lowercase);
    let group = group.map(str::trim).filter(|text| !text.is_empty());
    hosts
        .iter()
        .filter(|host| host.access != McpAccessLevel::Hidden)
        .filter(|host| match group {
            Some(group) => group_path_matches(host.group_path.as_deref(), group),
            None => true,
        })
        .filter(|host| match &query {
            Some(query) => host_matches_query(host, query),
            None => true,
        })
        .cloned()
        .collect()
}

fn host_matches_query(host: &HostSummary, query: &str) -> bool {
    host.name.to_lowercase().contains(query)
        || host
            .address
            .as_deref()
            .is_some_and(|address| address.to_lowercase().contains(query))
        || host
            .group_path
            .as_deref()
            .is_some_and(|group| group.to_lowercase().contains(query))
}
