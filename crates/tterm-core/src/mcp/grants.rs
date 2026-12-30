//! Pure MCP grant inheritance and production-guard resolution.
//!
//! Grants live in local settings keyed by host and group ids, while groups form
//! a tree. This module walks that tree without I/O so the inheritance rules can
//! be tested for every layout, including cycles and unknown ids.

use std::path::Path;

use crate::config::mcp_file::{
    McpGrants, load_mcp_grants_in, load_mcp_settings_in, mcp_grants_path, mcp_settings_path,
    save_mcp_grants_in,
};
use crate::mcp::policy::effective_level;
use crate::mcp::{ClientNarrowing, HostGrant, McpAccessLevel};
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

/// Removes any stored MCP grants belonging to deleted hosts.
///
/// Returns `true` when the grants file changed. A missing grants file is left
/// untouched so deleting a host never creates an empty policy file.
pub fn prune_grants_for_hosts_in(config_dir: &Path, host_ids: &[String]) -> Result<bool, String> {
    if host_ids.is_empty() || !mcp_grants_path(config_dir).exists() {
        return Ok(false);
    }
    let mut grants = load_mcp_grants_in(config_dir)?;
    let original = grants.clone();
    let removed = |id: &str| host_ids.iter().any(|host| host.as_str() == id);
    grants.hosts.retain(|id, _| !removed(id.as_str()));
    grants.protected_hosts.retain(|id| !removed(id.as_str()));
    grants.sudo_hosts.retain(|id| !removed(id.as_str()));
    if grants == original {
        return Ok(false);
    }
    save_mcp_grants_in(config_dir, &grants)?;
    Ok(true)
}

/// Removes any stored MCP grants belonging to deleted profile groups.
///
/// Returns `true` when the grants file changed. A missing grants file is left
/// untouched so deleting a group never creates an empty policy file.
pub fn prune_grants_for_groups_in(config_dir: &Path, group_ids: &[String]) -> Result<bool, String> {
    if group_ids.is_empty() || !mcp_grants_path(config_dir).exists() {
        return Ok(false);
    }
    let mut grants = load_mcp_grants_in(config_dir)?;
    let original = grants.clone();
    let removed = |id: &str| group_ids.iter().any(|group| group.as_str() == id);
    grants.groups.retain(|id, _| !removed(id.as_str()));
    grants.protected_groups.retain(|id| !removed(id.as_str()));
    if grants == original {
        return Ok(false);
    }
    save_mcp_grants_in(config_dir, &grants)?;
    Ok(true)
}

/// Computes the MCP access level a host would inherit after joining a group.
///
/// Returns `None` when MCP is disabled, neither policy file exists or the
/// resulting effective level is hidden.
pub fn inherited_group_mcp_level_in(
    config_dir: &Path,
    group_id: &str,
    groups: &[ProfileGroup],
) -> Result<Option<McpAccessLevel>, String> {
    if !mcp_grants_path(config_dir).exists() && !mcp_settings_path(config_dir).exists() {
        return Ok(None);
    }
    let settings = load_mcp_settings_in(config_dir)?;
    if !settings.enabled {
        return Ok(None);
    }
    let grants = load_mcp_grants_in(config_dir)?;
    let grant = resolve_group_grant(group_id, groups, &grants, settings.default_access);
    let level = effective_level(
        grant.access,
        settings.access_ceiling,
        &ClientNarrowing::default(),
        grant.protected,
    );
    Ok((level != McpAccessLevel::Hidden).then_some(level))
}
