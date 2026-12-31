//! The MCP grants page's tab, search, batch-selection and group-reset actions.

use std::path::Path;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Window};
use tterm_core::config::mcp_file::{McpGrants, save_mcp_grants_in};
use tterm_core::i18n::keys;
use tterm_core::mcp::McpAccessLevel;
use tterm_platform::native::run_blocking;

use crate::mcp::endpoint_host::McpEndpointHost;

use super::McpSetting;
use super::grants_state::{GrantsFilter, GrantsUiState, hosts_with_overrides_in_group};
use super::operations::GrantChange;
use super::state::{McpSubTab, PendingSudoConfirmation};

/// Applies a batch of grant changes and writes `mcp-grants.json` once.
///
/// An empty batch leaves the current grants and the file untouched.
pub(crate) fn apply_grant_changes(
    config_dir: &Path,
    current: &McpGrants,
    changes: &[GrantChange],
) -> Result<McpGrants, String> {
    if changes.is_empty() {
        return Ok(current.clone());
    }
    let mut next = current.clone();
    for change in changes {
        change.apply(&mut next);
    }
    save_mcp_grants_in(config_dir, &next)?;
    Ok(next)
}

fn sorted_selected_host_ids(ui: &GrantsUiState) -> Vec<String> {
    let mut ids: Vec<String> = ui.selected_host_ids.iter().cloned().collect();
    ids.sort();
    ids
}

impl McpSetting {
    /// Switches the active MCP settings tab.
    pub(crate) fn select_tab(&mut self, tab: McpSubTab, cx: &mut Context<Self>) {
        if self.state.active_tab != tab {
            self.audit_detail = None;
        }
        self.state.active_tab = tab;
        self.state.grants_ui.close_level_menu();
        cx.notify();
    }

    /// Saves a batch of grant changes through `mcp-grants.json` on a blocking worker.
    pub(crate) fn apply_grant_batch(&mut self, changes: Vec<GrantChange>, cx: &mut Context<Self>) {
        if self.state.saving || changes.is_empty() {
            return;
        }
        self.state.grants_ui.close_level_menu();
        let current = self.state.grants.clone();
        self.state.saving = true;
        self.revision = self.revision.wrapping_add(1);
        self.state.grants_error = None;
        cx.notify();
        let generation = self.generation;
        let config_dir = self.config_dir.clone();
        cx.spawn(async move |this, cx| {
            let result =
                run_blocking(move || apply_grant_changes(&config_dir, &current, &changes)).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.state.saving = false;
                match result {
                    Ok(next) => {
                        this.state.grants = next;
                        this.state.grants_error = None;
                        if let Some(host) = McpEndpointHost::from_app(cx) {
                            host.notify_tools_changed();
                        }
                    }
                    Err(error) => this.state.grants_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Sets the access level of every selected host in one write.
    pub(crate) fn batch_set_level(
        &mut self,
        level: Option<McpAccessLevel>,
        cx: &mut Context<Self>,
    ) {
        let changes = sorted_selected_host_ids(&self.state.grants_ui)
            .into_iter()
            .map(|id| GrantChange::SetHost { id, level })
            .collect();
        self.apply_grant_batch(changes, cx);
    }

    /// Marks every selected host as protected or unprotected in one write.
    pub(crate) fn batch_set_protected(&mut self, protected: bool, cx: &mut Context<Self>) {
        let changes = sorted_selected_host_ids(&self.state.grants_ui)
            .into_iter()
            .map(|id| GrantChange::ProtectHost { id, protected })
            .collect();
        self.apply_grant_batch(changes, cx);
    }

    /// Splits the selected hosts into sudo-eligible ids and the skipped protected count.
    pub(crate) fn selected_sudo_eligibility(&self) -> (Vec<String>, usize) {
        let mut eligible = Vec::new();
        let mut skipped = 0;
        for id in sorted_selected_host_ids(&self.state.grants_ui) {
            if self.host_is_protected(&id) {
                skipped += 1;
            } else {
                eligible.push(id);
            }
        }
        (eligible, skipped)
    }

    /// Enables sudo for the selected hosts after confirmation, or disables it in one write.
    pub(crate) fn request_batch_sudo(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        if enabled {
            let (eligible, skipped_protected) = self.selected_sudo_eligibility();
            if eligible.is_empty() {
                return;
            }
            self.state.confirming_sudo_risk = Some(PendingSudoConfirmation::Batch {
                host_ids: eligible,
                skipped_protected,
            });
            self.state.grants_ui.close_level_menu();
            cx.notify();
            return;
        }
        let changes = sorted_selected_host_ids(&self.state.grants_ui)
            .into_iter()
            .map(|id| GrantChange::SudoHost { id, enabled: false })
            .collect();
        self.apply_grant_batch(changes, cx);
    }

    /// Removes every host-level override inside a group in one write.
    pub(crate) fn reset_group_host_overrides(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let host_ids = hosts_with_overrides_in_group(
            group_id,
            &self.state.groups,
            &self.state.hosts,
            &self.state.grants,
        );
        let changes = host_ids
            .into_iter()
            .map(|id| GrantChange::SetHost { id, level: None })
            .collect();
        self.apply_grant_batch(changes, cx);
    }

    /// Creates the grants search field and subscribes to its text changes.
    pub(super) fn ensure_grants_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grants_search.is_some() {
            return;
        }
        let placeholder = self.text(cx, keys::mcp::GRANTS_SEARCH_PLACEHOLDER);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    this.set_grants_query(query, cx);
                }
            },
        );
        self.input_events.push(subscription);
        self.grants_search = Some(input);
    }

    /// Clears and focuses the grants search field.
    pub(crate) fn clear_grants_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = self.grants_search.clone() {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        self.set_grants_query(String::new(), cx);
    }

    /// Updates the grants search query.
    pub(crate) fn set_grants_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.state.grants_ui.query = query;
        self.state.grants_ui.close_level_menu();
        cx.notify();
    }

    /// Updates the grants kind filter.
    pub(crate) fn set_grants_filter(&mut self, filter: GrantsFilter, cx: &mut Context<Self>) {
        self.state.grants_ui.filter = filter;
        self.state.grants_ui.close_level_menu();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use tterm_core::config::mcp_file::load_mcp_grants_in;

    use super::*;

    fn grants_with_sudo(hosts: &[&str], protected: &[&str], sudo: &[&str]) -> McpGrants {
        McpGrants {
            groups: BTreeMap::new(),
            hosts: hosts
                .iter()
                .map(|id| (id.to_string(), McpAccessLevel::Trusted))
                .collect(),
            protected_groups: Vec::new(),
            protected_hosts: protected.iter().map(|id| id.to_string()).collect(),
            sudo_hosts: sudo.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn apply_grant_changes_sets_levels_for_multiple_hosts() {
        let dir = tempfile::tempdir().expect("a temporary config directory");
        let current = McpGrants::default();
        let changes = vec![
            GrantChange::SetHost {
                id: "host-a".to_string(),
                level: Some(McpAccessLevel::ReadOnly),
            },
            GrantChange::SetHost {
                id: "host-b".to_string(),
                level: Some(McpAccessLevel::Confirm),
            },
        ];
        let next = apply_grant_changes(dir.path(), &current, &changes).expect("grants save");
        assert_eq!(next.hosts.get("host-a"), Some(&McpAccessLevel::ReadOnly));
        assert_eq!(next.hosts.get("host-b"), Some(&McpAccessLevel::Confirm));
        let saved = load_mcp_grants_in(dir.path()).expect("grants load");
        assert_eq!(saved, next);
    }

    #[test]
    fn apply_grant_changes_batch_protect_clears_sudo() {
        let dir = tempfile::tempdir().expect("a temporary config directory");
        let current = grants_with_sudo(&[], &[], &["host-a", "host-b"]);
        let changes = vec![GrantChange::ProtectHost {
            id: "host-a".to_string(),
            protected: true,
        }];
        let next = apply_grant_changes(dir.path(), &current, &changes).expect("grants save");
        assert!(next.protected_hosts.contains(&"host-a".to_string()));
        assert!(!next.sudo_hosts.contains(&"host-a".to_string()));
        assert!(next.sudo_hosts.contains(&"host-b".to_string()));
        let saved = load_mcp_grants_in(dir.path()).expect("grants load");
        assert_eq!(saved, next);
    }

    #[test]
    fn apply_grant_changes_with_empty_batch_is_a_no_op() {
        let dir = tempfile::tempdir().expect("a temporary config directory");
        let current = grants_with_sudo(&["host-a"], &[], &[]);
        let next = apply_grant_changes(dir.path(), &current, &[]).expect("grants no-op");
        assert_eq!(next, current);
        assert!(
            !dir.path()
                .join(tterm_core::config::mcp_file::MCP_GRANTS_FILE)
                .exists()
        );
    }

    #[test]
    fn reset_overrides_applies_all_host_changes_in_one_write() {
        let dir = tempfile::tempdir().expect("a temporary config directory");
        let mut current = grants_with_sudo(&["host-a", "host-b", "host-c"], &[], &["host-c"]);
        current
            .hosts
            .insert("host-c".to_string(), McpAccessLevel::FullyTrusted);
        let changes = vec![
            GrantChange::SetHost {
                id: "host-a".to_string(),
                level: None,
            },
            GrantChange::SetHost {
                id: "host-b".to_string(),
                level: None,
            },
        ];
        let next = apply_grant_changes(dir.path(), &current, &changes).expect("grants save");
        assert!(!next.hosts.contains_key("host-a"));
        assert!(!next.hosts.contains_key("host-b"));
        assert_eq!(
            next.hosts.get("host-c"),
            Some(&McpAccessLevel::FullyTrusted)
        );
        assert!(next.sudo_hosts.contains(&"host-c".to_string()));
        let saved = load_mcp_grants_in(dir.path()).expect("grants load");
        assert_eq!(saved, next);
    }
}
