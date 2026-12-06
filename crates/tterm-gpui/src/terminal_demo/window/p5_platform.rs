//! Platform events the window owns: launch folders, notification clicks and
//! the tray's requests to open a page.
//!
//! These events are not tied to an existing tab, so they are handled before
//! the tab-scoped dispatch drops them. Opening a launch folder reuses the same
//! safe folder launch as a command-line folder, and a missing one becomes a
//! destructive toast instead of a broken tab.

use gpui_kit::{Context, Window};
use tterm_core::events::AppEvent;
use tterm_core::events::background::BackgroundEvent;
use tterm_core::events::launch_dir::LaunchDirEvent;
use tterm_core::events::notification::{ActivatedPayload, NotificationEvent};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::toast::ToastVariant;

use super::Prototype;
use super::session_workspace::launch::folder_launch;

impl Prototype {
    /// Applies the platform events that do not name an existing tab.
    ///
    /// Returns whether the event was consumed here instead of continuing to
    /// the tab-scoped dispatch.
    pub(super) fn handle_platform_event(
        &mut self,
        event: &AppEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            AppEvent::LaunchDir(LaunchDirEvent::Queued) => {
                let dirs = self.factory.sessions.services().app.launch_dirs.take();
                for dir in dirs {
                    if dir.exists() {
                        self.open_launch_directory(dir.path(), window, cx);
                    } else {
                        self.report_missing_launch_directory(dir.path(), cx);
                    }
                }
                true
            }
            AppEvent::Notification(NotificationEvent::Activated(payload)) => {
                self.activate_notified_tab(payload, window, cx);
                true
            }
            AppEvent::Background(BackgroundEvent::OpenTunnels) => {
                self.open_tunnel_page(window, cx);
                true
            }
            AppEvent::Background(BackgroundEvent::CheckUpdates) => {
                self.open_settings(window, cx);
                true
            }
            _ => false,
        }
    }

    /// Opens one local shell tab in `directory`, leaving the existing tabs,
    /// splits and saved workspace in place.
    fn open_launch_directory(
        &mut self,
        directory: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.next_id().is_none() {
            return;
        }
        if self.tunnel_page_is_open() {
            self.close_tunnel_page(window, cx);
        }
        if !self.deactivate_settings(window, cx) {
            return;
        }
        let previous = self.visible_ids();
        let saved_id = self.next_saved_id();
        let config = self.factory.config.read(cx).config().clone();
        let launch = folder_launch(saved_id, directory, &config);
        self.tabs
            .push(|id| self.factory.open_launch(id, launch, &self.ui.locale, cx));
        let new_id = self.tabs.active_id();
        self.splits.open(new_id);
        self.splits.focus(new_id);
        self.refresh_panes(previous, window, cx);
        self.tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
        self.mark_workspace_dirty(cx);
    }

    /// Reports a folder that a launch named but that no shell can start in.
    fn report_missing_launch_directory(&self, path: &str, cx: &mut Context<Self>) {
        let (title, description) = {
            let locale = self.ui.locale.read(cx);
            let title = locale
                .text(keys::LAUNCH_DIR_NOT_FOUND_TITLE)
                .unwrap_or_else(|error| {
                    eprintln!("tterm-gpui: failed to translate a folder notice: {error}");
                    keys::LAUNCH_DIR_NOT_FOUND_TITLE.as_str().to_string()
                });
            let arguments = [("path", ArgumentValue::Text(path))];
            let description = locale
                .translate(
                    TranslationRequest::new(keys::LAUNCH_DIR_NOT_FOUND_DESC).arguments(&arguments),
                )
                .unwrap_or_else(|error| {
                    eprintln!("tterm-gpui: failed to translate a folder notice: {error}");
                    format!("{}: {path}", keys::LAUNCH_DIR_NOT_FOUND_DESC.as_str())
                });
            (title, description)
        };
        self.push_toast(ToastVariant::Destructive, title, Some(description), cx);
    }

    /// Brings the tab a notification click names to the front, closing any
    /// page that covered the workspace first.
    fn activate_notified_tab(
        &mut self,
        payload: &ActivatedPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = payload.tab_id.as_deref().and_then(|wanted| {
            self.tabs.ordered().find_map(|(id, tab)| {
                let binding_matches = tab
                    .binding
                    .as_ref()
                    .is_some_and(|binding| binding.tab_id() == wanted);
                (binding_matches || tab.saved_id() == wanted).then_some(id)
            })
        }) else {
            return;
        };
        if self.tunnel_page_is_open() {
            self.close_tunnel_page(window, cx);
        }
        if !self.deactivate_settings(window, cx) {
            return;
        }
        self.select_tab(target, window, cx);
        self.tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
        // The tab is in sight now, so its mark and its toast are answered.
        self.clear_selected_tab_notifications(cx);
        cx.notify();
    }
}
