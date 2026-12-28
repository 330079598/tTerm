//! Closing one or many tab bindings and releasing their backend state.

use std::rc::Rc;
use std::sync::Arc;

use super::{SessionManager, TabBinding};

impl SessionManager {
    /// Closes a tab and releases every backend state item scoped to it.
    pub fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        let binding = self.tabs().remove(tab_id);
        let ssh = binding.as_ref().is_some_and(|binding| binding.is_ssh());
        if let Some(binding) = binding {
            binding.close_session_without_backend_kill();
        }
        {
            let mut attention = self.attention.borrow_mut();
            attention.clear_tab_attention(tab_id);
            attention.set_tab_password_prompt(tab_id, false);
            attention.set_tab_agent_status(tab_id, None);
        }
        self.release_sftp_pool(tab_id, ssh);
        self.services.close_tab(tab_id)
    }

    /// Closes several tabs, removing every binding under one map lock and
    /// releasing their backend sessions in one batch.
    pub fn close_tabs(&self, tab_ids: &[String]) -> Result<(), String> {
        let removed: Vec<(String, Rc<TabBinding>)> = {
            let mut tabs = self.tabs();
            tab_ids
                .iter()
                .filter_map(|tab_id| tabs.remove(tab_id).map(|binding| (tab_id.clone(), binding)))
                .collect()
        };
        for (_, binding) in &removed {
            binding.close_session_without_backend_kill();
        }
        {
            let mut attention = self.attention.borrow_mut();
            for (tab_id, _) in &removed {
                attention.clear_tab_attention(tab_id);
                attention.set_tab_password_prompt(tab_id, false);
                attention.set_tab_agent_status(tab_id, None);
            }
        }
        for (tab_id, binding) in &removed {
            self.release_sftp_pool(tab_id, binding.is_ssh());
        }
        self.services.close_tabs(tab_ids)
    }

    /// Closes every tab, as application shutdown does.
    pub fn close_all(&self) {
        let tabs: Vec<(String, Rc<TabBinding>)> = self.tabs().drain().collect();
        let mut tab_ids = Vec::with_capacity(tabs.len());
        for (tab_id, binding) in tabs {
            let ssh = binding.is_ssh();
            binding.close_session_without_backend_kill();
            {
                let mut attention = self.attention.borrow_mut();
                attention.clear_tab_attention(&tab_id);
                attention.set_tab_password_prompt(&tab_id, false);
                attention.set_tab_agent_status(&tab_id, None);
            }
            self.release_sftp_pool(&tab_id, ssh);
            tab_ids.push(tab_id);
        }
        if !tab_ids.is_empty() {
            let _ = self.services.close_tabs(&tab_ids);
        }
    }

    /// Closes the pooled SFTP connections of a closed SSH tab, so its channels
    /// and the side connection under them never outlive the tab, and asks the
    /// backend to drop the monitor session the tab may have pooled.
    fn release_sftp_pool(&self, tab_id: &str, ssh: bool) {
        if !ssh {
            return;
        }
        let services = Arc::clone(&self.services);
        let tab_id = tab_id.to_owned();
        self.services.shared.runtime.spawn(async move {
            crate::sftp_drawer::loader::release_tab_sftp(Arc::clone(&services), tab_id.clone())
                .await;
            // The monitor view already released the nonce it knew; the backend
            // also drops anything left for the tab under another generation.
            if let Err(error) = services
                .release_server_monitor_session(
                    tterm_core::monitor::ReleaseServerMonitorSessionInput {
                        tab_id,
                        session_nonce: None,
                    },
                )
                .await
            {
                eprintln!(
                    "tterm-gpui: failed to release a closed tab's server monitor session: {error}"
                );
            }
        });
    }
}
