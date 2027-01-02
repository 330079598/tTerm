//! The singleton, read-only Port Forwarding page.
//!
//! The page is a tab in the strip, not part of the pane tree: its data loads
//! only while it is open, it never owns a PTY, and it is never written into
//! the saved workspace. Like the settings tab, it stays in the strip when
//! another tab is selected and only leaves it when closed; closing the active
//! page returns to the pane that had focus.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::{App, AppContext, Context, Entity, FocusHandle, Window};
use tterm_core::events::AppEvent;
use tterm_core::events::tunnel::{TunnelEvent, TunnelState, TunnelStatus};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::chrome::toast::ToastCenter;
use crate::app::window::{Locale, Prototype};

pub(in crate::app::window) mod actions;
mod confirm;
pub(in crate::app::window) mod confirm_dialog;
pub(in crate::app::window) mod credentials;
pub(in crate::app::window) mod credentials_dialog;
pub(in crate::app::window) mod data;
pub(in crate::app::window) mod draft;
mod editor;
pub(in crate::app::window) mod editor_dialog;
mod editor_fields;
mod modal;
mod operations;
mod route;
mod start;
pub(in crate::app::window) mod view;
mod wiring;

pub(in crate::app::window) const OPEN_BUTTON_ID: &str = "tunnel-page-open";
/// The count of running tunnels drawn on the title-bar entry.
pub(in crate::app::window) const BADGE_ID: &str = "tunnel-page-running-badge";
pub(in crate::app::window) const TAB_ID: &str = "tunnel-page-tab";
pub(in crate::app::window) const CLOSE_BUTTON_ID: &str = "tunnel-page-close";

/// The page's data and view entities, plus the route state kept outside the
/// workspace's tabs and splits.
pub(in crate::app::window) struct TunnelPage {
    data: Entity<data::TunnelPageData>,
    view: Entity<view::TunnelPageView>,
    /// Whether the page's tab is in the strip, whether or not it is active.
    tab_open: bool,
    /// Whether the page is the active tab and owns the window content.
    open: bool,
    restore_focus: Option<FocusHandle>,
    /// The tunnels known to be running, kept while the page is closed so the
    /// title-bar badge does not need the page's data.
    running_ids: HashSet<String>,
}

impl TunnelPage {
    pub(in crate::app::window) fn new(
        services: Arc<AppServices>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Prototype>,
    ) -> Self {
        let data = cx.new(|cx| data::TunnelPageData::new(Arc::clone(&services), cx));
        let actions = operations::PageActions {
            services,
            data: data.clone(),
        };
        let view = cx.new(|cx| view::TunnelPageView::new(locale, theme, cx).with_actions(actions));
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
        Self {
            data,
            view,
            tab_open: false,
            open: false,
            restore_focus: None,
            running_ids: HashSet::new(),
        }
    }

    pub(in crate::app::window) fn apply_status(
        &mut self,
        status: TunnelStatus,
        cx: &mut Context<Prototype>,
    ) {
        self.remember_status(&status);
        self.data
            .update(cx, |data, cx| data.apply_status(status, cx));
    }

    /// Records whether one tunnel is running and reports whether that changed
    /// the set, so the caller only repaints when the badge can differ.
    fn remember_status(&mut self, status: &TunnelStatus) -> bool {
        match status.state {
            TunnelState::Running => self.running_ids.insert(status.id.clone()),
            _ => self.running_ids.remove(&status.id),
        }
    }

    /// The running tunnels the title-bar entry counts.
    ///
    /// A visible page has the live count from its model; otherwise the ids
    /// recorded as the events arrived answer for it.
    pub(in crate::app::window) fn running_count(&self, cx: &App) -> usize {
        let data = self.data.read(cx);
        if data.is_visible() && data.model().state == data::TunnelPageState::Ready {
            data.model().running_count
        } else {
            self.running_ids.len()
        }
    }

    /// Gives the page the keyboard after an overlay covering it closed.
    pub(in crate::app::window) fn focus(&self, window: &mut Window, cx: &mut Context<Prototype>) {
        self.view.update(cx, |view, cx| view.focus(window, cx));
    }

    /// Closes the open tunnel dialog, if any, and reports whether it did.
    ///
    /// The window's Escape handler asks this first, so losing the dialog does
    /// not also lose the page behind it.
    pub(in crate::app::window) fn dismiss_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Prototype>,
    ) -> bool {
        self.view
            .update(cx, |view, cx| view.dismiss_dialog(window, cx))
    }

    #[cfg(test)]
    pub(in crate::app::window) fn view_entity(&self) -> &Entity<view::TunnelPageView> {
        &self.view
    }

    #[cfg(test)]
    pub(in crate::app::window) fn data_generation(&self, cx: &App) -> u64 {
        self.data.read(cx).generation()
    }

    /// Replaces the page palette without rebuilding its data or route.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Prototype>) {
        self.view.update(cx, |view, cx| view.set_theme(theme, cx));
    }

    /// Applies the window's saved blur and opacity without losing page state.
    pub(in crate::app::window) fn set_window_appearance(
        &mut self,
        window_blur: bool,
        opacity_percent: u8,
        cx: &mut Context<Prototype>,
    ) {
        self.view.update(cx, |view, cx| {
            view.set_window_appearance(window_blur, opacity_percent, cx);
        });
    }

    /// Points the page at the window's toast stack, where its action failures
    /// and copy confirmations appear.
    pub(in crate::app::window) fn set_toast_center(
        &mut self,
        toast_center: Entity<ToastCenter>,
        cx: &mut Context<Prototype>,
    ) {
        self.view
            .update(cx, |view, _| view.set_toast_center(toast_center));
    }

    /// Applies a window event that belongs to the page, and consumes it.
    ///
    /// The running set follows every status even while the page is closed,
    /// because the title-bar badge is always on screen.
    pub(in crate::app::window) fn handle_event(
        &mut self,
        event: &AppEvent,
        cx: &mut Context<Prototype>,
    ) -> bool {
        let AppEvent::Tunnel(TunnelEvent::Status(status)) = event else {
            return false;
        };
        if self.remember_status(status) {
            cx.notify();
        }
        let visible = self.data.read(cx).is_visible();
        if visible {
            self.apply_status(status.clone(), cx);
        }
        true
    }
}

impl Prototype {
    /// Opens the singleton page without touching any session or pane.
    ///
    /// The first open adds the page's tab to the strip; a later open, from the
    /// title bar or the hidden tab itself, activates that same tab again.
    pub(in crate::app::window) fn open_tunnel_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_active_search(window, cx);
        if self.tunnel_page_is_open() {
            self.ui.tunnel_page.view.update(cx, |view, cx| {
                view.set_visible(true, cx);
            });
            self.ui.tunnel_page.data.update(cx, |data, cx| {
                data.open(cx);
                data.refresh(cx);
            });
            return;
        }
        self.clear_tab_flash();
        let was_settings = self.hide_settings_page();
        // The page takes the content area and the keyboard from an editor,
        // whose text and caret stay with its tab.
        self.deactivate_remote_editor(cx);
        self.picker = None;
        if !was_settings {
            // The page takes the keyboard while the panes stay mounted behind it,
            // so visible panes leave cleanly and drop any live preedit.
            for id in self.visible_ids() {
                if let Some(tab) = self.tabs.get(id) {
                    tab.leave(window, cx);
                }
            }
        }
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.dismiss(cx));
        self.ui
            .saved_connections
            .update(cx, |saved_connections, cx| saved_connections.dismiss(cx));
        let focus = self.tabs.active().view.read(cx).focus_handle();
        self.ui.tunnel_page.restore_focus = Some(focus);
        self.ui.tunnel_page.tab_open = true;
        self.ui.tunnel_page.open = true;
        self.ui.tunnel_page.view.update(cx, |view, cx| {
            view.set_visible(true, cx);
            view.focus(window, cx);
        });
        self.ui
            .tunnel_page
            .data
            .update(cx, |data, cx| data.open(cx));
        // The panes stay mounted behind the page, so their monitors pause
        // without releasing their pooled sessions.
        self.sync_server_monitor_activity(cx);
        cx.notify();
    }

    /// Hides the tunnel page without restoring workspace panes yet. Its tab
    /// stays in the strip.
    ///
    /// Callers that immediately switch to another tab or page use this so the
    /// covered panes are not woken and immediately torn down again.
    pub(in crate::app::window) fn hide_tunnel_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.tunnel_page_is_open() {
            return false;
        }
        self.ui.tunnel_page.open = false;
        self.ui.tunnel_page.restore_focus = None;
        self.ui.tunnel_page.view.update(cx, |view, cx| {
            view.set_visible(false, cx);
        });
        self.ui
            .tunnel_page
            .data
            .update(cx, |data, cx| data.close(cx));
        true
    }

    /// Leaves the active page for the workspace while keeping its tab, and
    /// restores the exact pane focus it replaced.
    pub(in crate::app::window) fn deactivate_tunnel_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tunnel_page_is_open() {
            return;
        }
        self.clear_tab_flash();
        let restore = self.ui.tunnel_page.restore_focus.take();
        self.hide_tunnel_page(cx);
        self.refresh_panes(Vec::new(), window, cx);
        if let Some(focus) = restore {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Removes the page's tab from the strip. An active page first returns to
    /// the pane it replaced; a hidden one just disappears.
    pub(in crate::app::window) fn close_tunnel_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tunnel_tab_is_open() {
            return;
        }
        self.deactivate_tunnel_page(window, cx);
        self.ui.tunnel_page.tab_open = false;
        cx.notify();
    }

    /// Whether the page's tab is in the strip, whether or not it is active.
    pub(in crate::app::window) fn tunnel_tab_is_open(&self) -> bool {
        self.ui.tunnel_page.tab_open
    }

    /// Whether the page is the active tab and owns the window content.
    pub(in crate::app::window) fn tunnel_page_is_open(&self) -> bool {
        self.ui.tunnel_page.open
    }

    /// Renders the page body while the title bar and tab strip stay mounted.
    pub(in crate::app::window) fn tunnel_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let model = self.ui.tunnel_page.data.read(cx).model().clone();
        self.ui
            .tunnel_page
            .view
            .update(cx, |view, cx| view.render_page(&model, window, cx))
    }

    pub(in crate::app::window) fn tunnel_page_title(&self, cx: &App) -> String {
        self.ui
            .locale
            .read(cx)
            .text(tterm_core::i18n::keys::tunnels::TITLE)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the tunnels title: {error}");
                tterm_core::i18n::keys::tunnels::TITLE.as_str().to_string()
            })
    }
}

impl Prototype {
    /// Hand the listener to the normal editor. Unsaved SSH tabs require an explicit profile.
    pub(in crate::app::window) fn forward_listener(
        &mut self,
        endpoint: std::net::SocketAddr,
        profile: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tunnel_page(window, cx);
        self.ui.tunnel_page.view.update(cx, |view, cx| {
            view.open_draft(
                draft::TunnelRuleDraft::for_listener(profile, endpoint),
                window,
                cx,
            )
        });
    }
}
