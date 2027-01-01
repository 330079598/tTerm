//! Splitting, restoring and zooming the workspace panes.

use gpui_kit::{Context, Window};
use tterm_core::workspace::tab::TabType;

use super::super::{Prototype, WindowTab};
use super::split_state::Edge;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::tabs::tab_duplicate::{DuplicateSession, can_duplicate};

impl WindowTab {
    /// Whether splitting this tab starts a fresh session of the same kind.
    pub(in crate::app::window) fn can_split(&self) -> bool {
        if !can_duplicate(self.saved()) {
            return false;
        }
        match self.saved().tab_type {
            TabType::Ssh | TabType::Serial | TabType::Telnet | TabType::RawTcp => true,
            TabType::Terminal => self.live_default_shell(),
            _ => false,
        }
    }
}

impl Prototype {
    pub(in crate::app::window) fn split_shell(
        &mut self,
        edge: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let original = self.tabs.active_id();
        // A page or editor in front owns the window, so the action has no
        // session pane to split and only flashes the tab in front.
        if !matches!(self.front_tab(), FrontTab::Session(_)) || !self.tabs.active().can_split() {
            self.nudge_active_tab(cx);
            return;
        }
        let Some(DuplicateSession { launch, title }) = self.duplicate_session(original, cx) else {
            self.nudge_active_tab(cx);
            return;
        };
        let previous = self.visible_ids();
        self.tabs
            .push(|id| self.factory.open_launch(id, launch, &self.ui.locale, cx));
        let new = self.tabs.active_id();
        if new == original {
            return;
        }
        self.apply_duplicate_title(new, title);
        self.refresh_local_titles(cx);
        self.splits.open(new);
        if self.tabs.active().can_split() && self.splits.split(new, original, edge) {
            self.sync_tab_order();
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.splits.close(new);
            self.release_tab(new, cx);
            self.tabs.select(original);
            self.nudge_active_tab(cx);
        }
    }

    pub(in crate::app::window) fn restore_single_group(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.visible_ids();
        if self.splits.ungroup(self.tabs.active_id()) {
            self.sync_tab_order();
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.nudge_active_tab(cx);
        }
    }

    pub(in crate::app::window) fn toggle_pane_zoom(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.visible_ids();
        if self.splits.toggle_zoom(self.tabs.active_id()) {
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.nudge_active_tab(cx);
        }
    }
}
