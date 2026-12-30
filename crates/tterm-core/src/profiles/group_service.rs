//! Commands that create, rename, move and delete profile groups, and file
//! profiles in them. Each returns what the groups page needs to redraw.

use crate::core::blocking::run_blocking;
use crate::profiles::storage::move_profiles;
use crate::profiles::types::ProfileGroup;
use crate::{
    profiles::groups::create_group, profiles::groups::delete_group, profiles::groups::list_groups,
    profiles::groups::move_group, profiles::groups::rename_group,
};

pub async fn list_profile_groups() -> Result<Vec<ProfileGroup>, String> {
    run_blocking(|| crate::db::read(list_groups)).await
}

/// Creates a group under `parent_id`, or at the top.
pub async fn create_profile_group(
    name: String,
    parent_id: Option<String>,
) -> Result<Vec<ProfileGroup>, String> {
    run_blocking(move || {
        crate::db::write(|transaction| {
            create_group(transaction, &name, parent_id.as_deref())?;
            list_groups(transaction)
        })
    })
    .await
}

pub async fn rename_profile_group(id: String, name: String) -> Result<Vec<ProfileGroup>, String> {
    run_blocking(move || {
        crate::db::write(|transaction| {
            rename_group(transaction, &id, &name)?;
            list_groups(transaction)
        })
    })
    .await
}

/// Moves a group, with what it holds, under `parent_id` or to the top.
pub async fn move_profile_group(
    id: String,
    parent_id: Option<String>,
) -> Result<Vec<ProfileGroup>, String> {
    run_blocking(move || {
        crate::db::write(|transaction| {
            move_group(transaction, &id, parent_id.as_deref())?;
            list_groups(transaction)
        })
    })
    .await
}

/// Deletes a group; its profiles and groups move up to its parent.
pub async fn delete_profile_group(id: String) -> Result<Vec<ProfileGroup>, String> {
    let group_id = id.clone();
    let groups = run_blocking(move || {
        crate::db::write(|transaction| {
            delete_group(transaction, &id)?;
            list_groups(transaction)
        })
    })
    .await?;
    let result = crate::config::paths::get_config_path().and_then(|config_dir| {
        crate::mcp::grants::prune_grants_for_groups_in(&config_dir, &[group_id])
    });
    if let Err(error) = result {
        eprintln!("Failed to prune MCP grants for deleted group: {error}");
    }
    Ok(groups)
}

/// Files profiles in `group_id` (ungrouped for none), before `target_id` or
/// last, in the order they had among themselves.
pub async fn move_profiles_to_group(
    ids: Vec<String>,
    group_id: Option<String>,
    target_id: Option<String>,
) -> Result<(), String> {
    run_blocking(move || {
        crate::db::write(|transaction| {
            if let Some(group_id) = group_id.as_deref()
                && !list_groups(transaction)?
                    .iter()
                    .any(|group| group.id == group_id)
            {
                return Err("This group no longer exists".to_string());
            }
            move_profiles(transaction, &ids, group_id.as_deref(), target_id.as_deref())
        })
    })
    .await
}
