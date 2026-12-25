//! The known-hosts list's reload, search, selection and delete actions.

use gpui_kit::Context;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::ssh::store::KnownHostEntry;

use super::super::SecuritySetting;
use super::super::actions;
use super::super::state::SecurityConfirmKind;

impl SecuritySetting {
    /// Reads every trusted host key again.
    pub fn reload_known_hosts(&mut self, cx: &mut Context<Self>) {
        let handle = self.runtime().spawn(actions::list_known_hosts());
        self.spawn(cx, handle, |this, result, _cx| match result {
            Ok(entries) => {
                this.state.known_hosts = entries;
                this.state.known_hosts_error = None;
                this.state.prune_known_host_selection();
            }
            Err(error) => this.state.known_hosts_error = Some(error),
        });
    }

    pub fn set_known_host_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.state.known_hosts_query = query;
        cx.notify();
    }

    pub fn toggle_known_host(&mut self, id: i64, cx: &mut Context<Self>) {
        self.state.toggle_known_host_selection(id);
        cx.notify();
    }

    pub fn select_all_filtered_known_hosts(&mut self, cx: &mut Context<Self>) {
        self.state.select_all_filtered_known_hosts();
        cx.notify();
    }

    /// Asks for confirmation before removing one trusted host key.
    pub fn request_delete_known_host(&mut self, entry: &KnownHostEntry, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::DeleteKnownHosts {
            ids: vec![entry.id],
            count: 1,
        });
        cx.notify();
    }

    /// Asks for confirmation before removing every selected host key.
    pub fn request_delete_selected_known_hosts(&mut self, cx: &mut Context<Self>) {
        let ids = self.state.selected_known_host_ids.clone();
        if ids.is_empty() {
            return;
        }
        self.state.confirm = Some(SecurityConfirmKind::DeleteKnownHosts {
            count: ids.len(),
            ids,
        });
        cx.notify();
    }

    pub(super) fn delete_known_hosts(&mut self, ids: Vec<i64>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.state.notice = None;
        let deleting = ids.clone();
        let removed: Vec<KnownHostEntry> = self
            .state
            .known_hosts
            .iter()
            .filter(|entry| ids.contains(&entry.id))
            .cloned()
            .collect();
        let handle = self.runtime().spawn(actions::delete_known_hosts(ids));
        self.spawn(cx, handle, move |this, result, cx| match result {
            Ok(_) => {
                this.state
                    .known_hosts
                    .retain(|entry| !deleting.contains(&entry.id));
                this.state.prune_known_host_selection();
                this.state.known_hosts_error = None;
                let description = removed.first().map(|entry| {
                    let host = format!("{}:{}", entry.host, entry.port);
                    this.translated(
                        cx,
                        TranslationRequest::new(keys::security::KNOWN_HOSTS_DELETED_DESCRIPTION)
                            .arguments(&[("host", ArgumentValue::Text(&host))]),
                    )
                });
                this.show_notice(keys::security::KNOWN_HOSTS_DELETED, description, cx);
            }
            Err(error) => this.state.known_hosts_error = Some(error),
        });
    }
}
