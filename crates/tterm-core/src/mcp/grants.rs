//! Pure MCP grant inheritance and production-guard resolution.
//!
//! Grants live in local settings keyed by host and group ids, while groups form
//! a tree. This module walks that tree without I/O so the inheritance rules can
//! be tested for every layout, including cycles and unknown ids.

use crate::config::mcp_file::McpGrants;
use crate::mcp::{HostGrant, McpAccessLevel};
use crate::profiles::types::ProfileGroup;

/// The groups from `group_id` upward, nearest first, stopping at an unknown id
/// or a cycle.
fn group_lineage<'a>(group_id: Option<&str>, groups: &'a [ProfileGroup]) -> Vec<&'a str> {
    let mut lineage = Vec::new();
    let mut current = group_id;
    while let Some(id) = current {
        if lineage.contains(&id) {
            break;
        }
        let Some(group) = groups.iter().find(|group| group.id == id) else {
            break;
        };
        lineage.push(group.id.as_str());
        current = group.parent_id.as_deref();
    }
    lineage
}

/// Resolves the effective MCP grant for one profile group.
///
/// A group's own grant beats its ancestors, and a group with none inherits
/// from its nearest granted ancestor before falling back to `default_access`.
/// The production guard is set when the group or any ancestor is protected.
pub fn resolve_group_grant(
    group_id: &str,
    groups: &[ProfileGroup],
    grants: &McpGrants,
    default_access: McpAccessLevel,
) -> HostGrant {
    let lineage = group_lineage(Some(group_id), groups);
    let access = lineage
        .iter()
        .find_map(|id| grants.groups.get(*id).copied())
        .unwrap_or(default_access);
    let protected = lineage.iter().any(|id| {
        grants
            .protected_groups
            .iter()
            .any(|protected| protected == id)
    });
    HostGrant {
        access,
        protected,
        sudo_allowed: false,
    }
}

/// Resolves the effective MCP grant for one host.
///
/// A host-level grant beats every group. Otherwise the nearest group in the
/// host's lineage with an explicit grant wins, and a host with none falls back
/// to `default_access`. The production guard is set when the host or any group
/// in its lineage is marked protected.
pub fn resolve_host_grant(
    host_id: &str,
    group_id: Option<&str>,
    groups: &[ProfileGroup],
    grants: &McpGrants,
    default_access: McpAccessLevel,
) -> HostGrant {
    let lineage = group_lineage(group_id, groups);
    let access = grants
        .hosts
        .get(host_id)
        .copied()
        .or_else(|| {
            lineage
                .iter()
                .find_map(|id| grants.groups.get(*id).copied())
        })
        .unwrap_or(default_access);
    let protected = grants.protected_hosts.iter().any(|id| id == host_id)
        || lineage.iter().any(|id| {
            grants
                .protected_groups
                .iter()
                .any(|protected| protected == id)
        });
    let sudo_allowed = !protected && grants.sudo_hosts.iter().any(|id| id == host_id);
    HostGrant {
        access,
        protected,
        sudo_allowed,
    }
}
