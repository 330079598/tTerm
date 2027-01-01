//! The window's answer to the requests the settings page raises.
//!
//! The page itself cannot own the About dialog, close the route or open a saved
//! profile: those belong to the window that mounts it. It emits an event
//! instead, and this module runs the effect once the page's own update has
//! finished, so the window never borrows the page a second time while it is
//! still being updated.

use gpui_kit::{Context, Window};
use tterm_core::updater::state::UpdateChannel;
use tterm_ui::components::toast::ToastVariant;

use crate::app::window::Prototype;
use crate::app::window::settings::settings_page::SettingsPageEvent;

/// One update operation the settings page asked the window to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateAction {
    Check,
    DownloadAndInstall,
    Install(UpdateChannel),
    Retry,
    Restart,
}

impl Prototype {
    /// Subscribes the window to the settings page's window-level requests once.
    ///
    /// The subscription needs the window the page is mounted in, so it is
    /// installed on the first frame instead of in the constructor.
    pub(in crate::app::window) fn subscribe_settings_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            SettingsPageEvent::ProfilesDeleted(ids) => {
                self.handle_deleted_profiles(&ids, window, cx);
            }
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
            SettingsPageEvent::OpenLogLibrary => self.open_log_library(None, cx),
            SettingsPageEvent::CheckForUpdates => {
                self.request_update_action(UpdateAction::Check, cx);
            }
            SettingsPageEvent::DownloadAndInstallUpdate => {
                self.request_update_action(UpdateAction::DownloadAndInstall, cx);
            }
            SettingsPageEvent::InstallDownloadedUpdate(channel) => {
                self.request_update_action(UpdateAction::Install(channel), cx);
            }
            SettingsPageEvent::RetryUpdate => {
                self.request_update_action(UpdateAction::Retry, cx);
            }
            SettingsPageEvent::RequestAppRestart => {
                self.confirm_session_restart(window, cx);
            }
        }
    }

    /// Ask once for both the settings and notification actions. Dismissing
    /// the platform prompt must leave the sessions and the updater untouched.
    fn confirm_session_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::{PromptButton, PromptLevel};
        use tterm_core::i18n::keys;
        use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
        let count = self
            .tabs
            .ordered()
            .filter(|(_, tab)| {
                tab.binding
                    .as_ref()
                    .and_then(|binding| binding.session())
                    .is_some_and(|session| session.is_live())
            })
            .count();
        let context = self.background_context(cx);
        let tunnels = context.tunnels.active_count();
        let transfers = self.ui.transfer_manager.read(cx).active_transfer_count();
        if count == 0 && transfers == 0 && tunnels == 0 && context.unuploaded_files.is_empty() {
            self.request_update_action(UpdateAction::Restart, cx);
            return;
        }
        let locale = self.ui.locale.read(cx);
        let text = |key| {
            locale
                .text(key)
                .unwrap_or_else(|_| key.as_str().to_string())
        };
        let title = text(keys::updates::RESTART_SESSIONS_TITLE);
        let counted = |key, n: usize| {
            locale
                .translate(
                    TranslationRequest::new(key)
                        .count(n as f64)
                        .arguments(&[("count", ArgumentValue::Number(n as f64))]),
                )
                .unwrap_or_else(|_| text(key))
        };
        let mut details = Vec::new();
        if count > 0 {
            details.push(counted(keys::updates::RESTART_SESSIONS_DESC, count));
        }
        if tunnels > 0 {
            details.push(counted(keys::QUIT_GUARD_TUNNELS, tunnels));
        }
        if transfers > 0 {
            details.push(counted(
                keys::window::TABS_CLOSE_ACTIVE_TRANSFER_TITLE,
                transfers,
            ));
        }
        if !context.unuploaded_files.is_empty() {
            details.push(text(keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_DESCRIPTION));
            details.push(context.unuploaded_files.join(", "));
        }
        let detail = details.join("\n");
        let answers = [
            PromptButton::cancel(text(keys::COMMON_CANCEL)),
            PromptButton::new(text(keys::updates::RESTART_ANYWAY)),
        ];
        let answer = window.prompt(PromptLevel::Warning, &title, Some(&detail), &answers, cx);
        cx.spawn(async move |this, cx| {
            if matches!(answer.await, Ok(1)) {
                let _ = this.update(cx, |this, cx| {
                    this.request_update_action(UpdateAction::Restart, cx)
                });
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.ui
                        .update_manager
                        .update(cx, |manager, cx| manager.restore_restart_toast(cx))
                });
            }
        })
        .detach();
    }

    /// Hands one update operation to the window's updater.
    ///
    /// The window owns the updater, so the settings page only forwards what
    /// its buttons asked for; the manager reports every result back to the
    /// page through its own subscription.
    fn request_update_action(&mut self, action: UpdateAction, cx: &mut Context<Self>) {
        self.ui
            .update_manager
            .update(cx, |manager, cx| match action {
                UpdateAction::Check => manager.check_now(cx),
                UpdateAction::DownloadAndInstall => manager.download_and_install(cx),
                UpdateAction::Install(channel) => manager.install_downloaded(channel, cx),
                UpdateAction::Retry => manager.retry(cx),
                UpdateAction::Restart => manager.request_restart(cx),
            });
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
