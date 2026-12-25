//! Connects the layout picker to the workspace and the tab it edits.

use gpui_kit::{Context, Window};

use super::TemplateTarget;
use crate::app::window::Prototype;

impl Prototype {
    /// Opens the picker for the active tab.
    pub(in crate::app::window) fn open_layout_templates(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_layout_templates_for(self.tabs.active_id(), window, cx);
    }

    /// Opens the picker for `tab`, which the strip menu names even when it is
    /// not the active one.
    pub(in crate::app::window) fn open_layout_templates_for(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.layout_template_target(tab) else {
            return;
        };
        // The page would hide the picker, so leaving it comes before opening
        // one, and a page that cannot close yet leaves the picker closed too.
        if self.settings_is_open() && !self.deactivate_settings(window, cx) {
            return;
        }
        self.deactivate_tunnel_page(window, cx);
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.open(target, window, cx));
    }

    /// Keeps the picker attached to the same tab and closes it when that tab
    /// disappears.
    pub(in crate::app::window) fn sync_layout_template_target(&mut self, cx: &mut Context<Self>) {
        let tab = self.ui.template_ui.read(cx).target_tab();
        let target = tab.and_then(|tab| self.layout_template_target(tab));
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.sync_target(target, cx));
    }

    fn layout_template_target(&self, tab: usize) -> Option<TemplateTarget> {
        self.tabs.get(tab)?;
        Some(TemplateTarget {
            tab,
            root: self.splits.root(tab)?.clone(),
            can_copy: self.template_can_add_panes(tab),
        })
    }
}
