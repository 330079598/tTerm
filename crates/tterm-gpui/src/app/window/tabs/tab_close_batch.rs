//! Closing several session tabs with one workspace refresh and one backend
//! release.

use gpui_kit::{Context, Window};

use crate::app::window::Prototype;

impl Prototype {
    /// Closes the session panes in `panes` in one batch.
    ///
    /// The window keeps its last tab, just as a single close does. All other
    /// effects run once after the loop so collapsing many cards does not
    /// refresh the workspace or lock `PtyMap` per tab.
    pub(in crate::app::window) fn close_tabs_batch(
        &mut self,
        panes: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = self.tabs.active_id();
        let mut active_closed = false;
        let mut peer = None;
        let mut tab_ids = Vec::new();
        let mut closed_any = false;
        self.clear_tab_flash();
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let previous = self.visible_ids();
        for pane in panes.iter().copied() {
            if self.tabs.get(pane).is_none() || self.tabs.len() <= 1 {
                continue;
            }
            let fallback = self.splits.close(pane);
            if pane == active_id {
                active_closed = true;
                peer = fallback;
            }
            let Some(closed) = self.tabs.close(pane) else {
                continue;
            };
            closed_any = true;
            self.forget_tab_title_state(closed.saved().id.as_str());
            self.shutdown_server_monitor(&closed, cx);
            if let Some(binding) = closed.binding {
                let tab_id = binding.tab_id().to_owned();
                if let Some(drawer) = self.ui.sftp_drawer.clone() {
                    drawer.update(cx, |drawer, cx| drawer.remove_tab(&tab_id, cx));
                }
                self.ssh_prompts.clear_tab(&tab_id);
                self.remove_tab_notifications(&tab_id);
                tab_ids.push(tab_id);
            }
        }
        if !closed_any {
            return;
        }
        if !tab_ids.is_empty()
            && let Err(error) = self.factory.sessions.close_tabs(&tab_ids)
        {
            eprintln!("Failed to close terminal tabs: {error}");
        }
        self.refresh_local_titles(cx);
        self.sync_tab_order();
        if active_closed {
            if let Some(peer) = peer.filter(|id| self.tabs.get(*id).is_some()) {
                self.tabs.select(peer);
            }
            self.splits.focus(self.tabs.active_id());
        }
        if page_open {
            self.tabs.active().leave(window, cx);
        } else {
            self.refresh_panes(previous, window, cx);
        }
        self.mark_workspace_dirty(cx);
        cx.notify();
    }
}
