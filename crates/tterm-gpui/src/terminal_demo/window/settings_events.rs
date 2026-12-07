//! The window's answer to the requests the settings page raises.
//!
//! The page itself cannot own the About dialog, close the route or open a saved
//! profile: those belong to the window that mounts it. It emits an event
//! instead, and this module runs the effect once the page's own update has
//! finished, so the window never borrows the page a second time while it is
//! still being updated.

use gpui_kit::{Context, Window};
use tterm_ui::components::toast::ToastVariant;

use super::Prototype;
use super::settings_page::SettingsPageEvent;

impl Prototype {
    /// Subscribes the window to the settings page's window-level requests once.
    ///
    /// The subscription needs the window the page is mounted in, so it is
    /// installed on the first frame instead of in the constructor.
    pub(super) fn subscribe_settings_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ui.settings_events.is_some() {
            return;
        }
        let page = self.ui.settings_page.clone();
        self.ui.settings_events = Some(cx.subscribe_in(
            &page,
            window,
            |_prototype, _, event: &SettingsPageEvent, window, cx| {
                // The page is still inside the update that emitted this event,
                // so its effect waits until that update has returned.
                let event = event.clone();
                let root = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    let _ = root.update(cx, |prototype, cx| {
                        prototype.handle_settings_page_event(event, window, cx);
                    });
                });
            },
        ));
    }

    /// Runs one request the settings page raised.
    fn handle_settings_page_event(
        &mut self,
        event: SettingsPageEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            SettingsPageEvent::OpenAbout => self.open_about_dialog(window, cx),
            SettingsPageEvent::ConnectProfile(profile_id) => {
                self.connect_saved_profile(profile_id, window, cx);
            }
            SettingsPageEvent::EditProfile(profile_id) => {
                // The picker only renders once the page is gone, so the route
                // closes before the editor opens over the workspace.
                if self.close_settings(window, cx) {
                    self.ui.saved_connections.update(cx, |profiles, cx| {
                        profiles.open_edit_profile_by_id(profile_id, window, cx);
                    });
                }
            }
            SettingsPageEvent::Toast {
                message,
                description,
                destructive,
            } => {
                let variant = if destructive {
                    ToastVariant::Destructive
                } else {
                    ToastVariant::Default
                };
                self.push_toast(variant, message, description, cx);
            }
            SettingsPageEvent::OpenUrl(url) => (self.factory.link_opener)(url, cx),
            SettingsPageEvent::OpenThemeEditor { theme_id, create } => {
                // The editor modal is the next step of the Appearance work;
                // until it is mounted, the request names the theme it opens on.
                eprintln!("tterm-gpui: theme editor requested for {theme_id} (create: {create})");
            }
            SettingsPageEvent::OpenThemeImport => {
                // The import modal arrives after the editor; the request is
                // kept as a hook so the page does not own either modal.
                eprintln!("tterm-gpui: theme import requested");
            }
        }
    }

    /// Opens a saved profile in a new tab and reports a failure as a toast.
    ///
    /// The page is closed first so the new tab appears behind the workspace
    /// rather than under it.
    fn connect_saved_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.close_settings(window, cx) {
            return;
        }
        let task = self.open_saved_profile(profile_id, window, cx);
        cx.spawn_in(window, async move |prototype, cx| {
            if let Err(error) = task.await {
                let _ = prototype.update(cx, |prototype, cx| {
                    prototype.push_toast(ToastVariant::Destructive, error, None, cx);
                });
            }
        })
        .detach();
    }

    /// Shows the window's About dialog and remembers where the keyboard was.
    pub(crate) fn open_about_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A second ask must not replace the focus the open dialog gives back.
        if self.ui.about_dialog.read(cx).is_open() {
            return;
        }
        let return_focus = window.focused(cx);
        self.ui.about_dialog.update(cx, |dialog, cx| {
            dialog.open(return_focus, window, cx);
        });
    }
}
