//! The tab lifecycle: renaming, duplicating, reopening and guarded closing.
//!
//! Every surface here floats above the workspace, owns the keyboard while it
//! is open, and keeps its state between renders inside [`TabLifecycleState`]
//! so the window root only has to paint one overlay.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, FocusHandle, KeyDownEvent, Window};
use tterm_core::workspace::tab_icons::TabIconStyle;
use tterm_core::workspace::tabs_state::reopen::history::ClosedEntry;

use crate::app::window::Prototype;
use crate::app::window::tabs::tab_close_guard::CloseGuard;
use crate::tab_icon_picker::TabIconPicker;

/// The rename dialog, while it is open.
pub(in crate::app::window) struct TabRenameDialog {
    /// The session tab being renamed.
    pub(in crate::app::window) tab: usize,
    /// The title the tab showed when the dialog opened, so an unchanged
    /// name leaves the tab as it is.
    pub(in crate::app::window) original: String,
    /// The name field, created with the tab's current title.
    pub(in crate::app::window) input: Entity<InputState>,
    /// Bounds the dialog's focus while it is on screen.
    pub(in crate::app::window) focus: FocusHandle,
    /// Where the keyboard returns when the dialog closes.
    pub(in crate::app::window) restore_focus: Option<FocusHandle>,
    /// The icon editor, while icons are on and the tab is a session tab.
    ///
    /// It reports every choice to `icon_draft` rather than to the tab, so the
    /// icon changes only once, when the dialog confirms, exactly as
    /// `RenameDialog.tsx` does.
    pub(in crate::app::window) icon: Option<Entity<TabIconPicker>>,
    /// The icon the tab showed when the dialog opened, so a choice equal to
    /// it writes nothing.
    pub(in crate::app::window) icon_original: Option<TabIconStyle>,
    /// The choice the picker last reported, applied on confirm and dropped on
    /// cancel.
    pub(in crate::app::window) icon_draft: Option<TabIconStyle>,
}

/// The tab lifecycle state a window keeps between renders.
#[derive(Default)]
pub(in crate::app::window) struct TabLifecycleState {
    /// The rename dialog, while it is open.
    pub(in crate::app::window) rename: Option<TabRenameDialog>,
    /// The closings Reopen Closed Tab can undo, oldest first.
    pub(in crate::app::window) closed: Vec<ClosedEntry>,
    /// The confirmation standing between a close request and its close.
    pub(in crate::app::window) close: Option<CloseGuard>,
}

impl Prototype {
    /// Moves one pane of a split card into a card of its own.
    ///
    /// The sessions keep running: only the card layout changes. A pane that
    /// is already alone has nowhere to move, so it flashes instead.
    pub(in crate::app::window) fn move_pane_to_new_tab(
        &mut self,
        tab_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tabs.get(tab_id).is_none() {
            return false;
        }
        let previous = self.visible_ids();
        if !self.splits.break_out(tab_id) {
            self.nudge_active_tab(cx);
            return false;
        }
        self.sync_tab_order();
        self.tabs.select(tab_id);
        self.splits.focus(tab_id);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
        true
    }

    /// Everything the tab lifecycle paints above the workspace.
    pub(in crate::app::window) fn tab_action_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.ui.lifecycle.close.is_some() {
            return self.close_guard_overlay(window, cx);
        }
        self.tab_rename_overlay(window, cx)
    }

    /// Offers the key to the tab lifecycle's open surface.
    pub(in crate::app::window) fn tab_actions_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.lifecycle.close.is_some() {
            return self.close_guard_modal_key(event, window, cx);
        }
        self.tab_rename_modal_key(event, window, cx)
    }

    /// The floating surfaces of the workspace, in paint order.
    ///
    /// The pages own the window while they are open, so the panes' own
    /// surfaces are left out then. The tab-bar surfaces (`tab_context_menu` and
    /// `picker_panel`) float above every tab, including the Settings and Port
    /// Forwarding pages, so their actions still render while a page is open.
    /// Every surface is a child of the window root itself, so it covers the
    /// window rather than a box of its own.
    pub(in crate::app::window) fn workspace_overlays(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let mut overlays = Vec::new();
        if let Some(menu) = self.ui.tab_context_menu.element() {
            overlays.push(menu.into_any_element());
        }
        if let Some(picker) = self.picker_panel(window, cx) {
            overlays.push(picker.into_any_element());
        }
        if !page_open {
            if let Some(paste) = self.tabs.active().paste_controller.clone() {
                overlays.push(paste.into_any_element());
            }
            overlays.push(self.ui.template_ui.clone().into_any_element());
        }
        // Saved Connections floats above Settings and Port Forwarding as well as
        // the workspace, matching the command library and collapsed-tabs panel.
        overlays.push(self.ui.saved_connections.clone().into_any_element());
        overlays.extend(
            [
                self.sftp_overlay(window, cx),
                self.transfer_overlay(window, cx),
                self.broadcast_overlay(window, cx),
                self.command_library_overlay(window, cx),
                // The panel sits above the other floating surfaces, so the
                // drawer and the transfer list never cover it, and below every
                // prompt, so a password question is never behind its backdrop.
                self.collapsed_tabs_overlay(window, cx),
                self.mcp_indicator_overlay(cx),
                self.background_prompt(window, cx),
                self.proxy_command_prompt(window, cx),
                self.mcp_approval_prompt(window, cx),
                self.tunnel_host_key_prompt(window, cx),
                self.ssh_prompt(window, cx),
            ]
            .into_iter()
            .flatten(),
        );
        if let Some(dialog) = self.remote_agent_dialog.clone() {
            overlays.push(dialog.into_any_element());
        }
        overlays.extend(self.tab_action_overlays(window, cx));
        // The update modal floats above the pages and the workspace prompts,
        // and below the toasts the window paints after every overlay.
        if let Some(dialog) = self
            .ui
            .update_manager
            .update(cx, |manager, cx| manager.modal_element(cx))
        {
            overlays.push(dialog);
        }
        // The startup unlock prompt floats above the workspace modals but
        // below the About dialog, so opening About over it still works.
        overlays.extend(self.startup_unlock_overlay(window, cx));
        // The About dialog is the topmost surface: the menu and the General
        // page both open it above whatever the window was showing.
        if let Some(dialog) = self.ui.about_dialog.read(cx).element() {
            overlays.push(dialog);
        }
        overlays
    }
}
