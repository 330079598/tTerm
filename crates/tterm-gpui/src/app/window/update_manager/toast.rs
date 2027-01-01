//! The persistent toast one update state shows.
//!
//! The statuses map exactly like `AppUpdateManager.tsx`: progress stays a
//! `Default` card without an action, a ready release offers `Restart`, a
//! failure offers `Retry` when the updater says it can, and every other status
//! takes the card down.

use std::rc::Rc;

use gpui_kit::{App, Context};
use tterm_core::i18n::keys;
use tterm_core::updater::state::{UpdateErrorCode, UpdateStatus};
use tterm_ui::components::toast::{ToastAction, ToastVariant};

use super::{TOAST_KEY, UpdateManager};
use crate::settings::updates::progress_percent;

/// What one state's toast says and offers.
struct Notification {
    variant: ToastVariant,
    title: String,
    description: Option<String>,
    action: Option<ToastAction>,
}

impl UpdateManager {
    /// The toast action closes its card before the confirmation has a result.
    pub(in crate::app::window) fn restore_restart_toast(&mut self, cx: &mut Context<Self>) {
        if self.state.status == UpdateStatus::Ready {
            self.dismissed_toast_status = None;
            self.sync_toast(cx);
        }
    }

    /// Replaces, dismisses or leaves the updater's toast for the current state.
    pub(super) fn sync_toast(&mut self, cx: &mut Context<Self>) {
        let status = self.state.status;
        if self.dismissed_toast_status == Some(status) {
            return;
        }
        let Some(notification) = self.notification(cx) else {
            self.toasts
                .update(cx, |center, cx| center.dismiss_persistent(TOAST_KEY, cx));
            self.shown_toast_status = None;
            return;
        };
        self.toasts.update(cx, |center, cx| {
            center.push_persistent(
                TOAST_KEY.to_string(),
                notification.variant,
                notification.title,
                notification.description,
                notification.action,
                cx,
            )
        });
        self.shown_toast_status = Some(status);
    }

    /// The toast the current status shows, or nothing for a status without one.
    fn notification(&self, cx: &App) -> Option<Notification> {
        let state = &self.state;
        let version = state.latest_version.as_deref();
        match state.status {
            UpdateStatus::Downloading => {
                let total = state.total_bytes.filter(|total| *total > 0);
                let description = match total {
                    Some(_) => self.progress_text(
                        cx,
                        version,
                        progress_percent(state.downloaded_bytes, total),
                    ),
                    None => self.version_text(cx, keys::updates::DOWNLOADING_DESC, version),
                };
                Some(Notification {
                    variant: ToastVariant::Default,
                    title: self.text(cx, keys::updates::DOWNLOADING_TITLE),
                    description: Some(description),
                    action: None,
                })
            }
            UpdateStatus::Installing => Some(Notification {
                variant: ToastVariant::Default,
                title: self.text(cx, keys::updates::INSTALLING_TITLE),
                description: Some(self.version_text(cx, keys::updates::INSTALLING_DESC, version)),
                action: None,
            }),
            UpdateStatus::Ready => Some(Notification {
                variant: ToastVariant::Success,
                title: self.text(cx, keys::updates::READY_TITLE),
                description: Some(self.version_text(cx, keys::updates::READY_DESC, version)),
                action: Some(self.restart_action(cx)),
            }),
            UpdateStatus::Error => {
                let description = match state.error_code {
                    Some(UpdateErrorCode::DownloadedUpdateUnavailable) => {
                        Some(self.text(cx, keys::updates::DOWNLOADED_UNAVAILABLE))
                    }
                    None => state.error.clone(),
                };
                let action = state.can_retry.then(|| self.retry_action(cx));
                Some(Notification {
                    variant: ToastVariant::Destructive,
                    title: self.text(cx, keys::updates::FAILED_TITLE),
                    description,
                    action,
                })
            }
            UpdateStatus::Idle
            | UpdateStatus::Checking
            | UpdateStatus::Available
            | UpdateStatus::NotAvailable
            | UpdateStatus::Downloaded => None,
        }
    }

    /// The `Restart` button of a ready release.
    fn restart_action(&self, cx: &App) -> ToastAction {
        let this = self.this.clone();
        ToastAction {
            label: self.text(cx, keys::updates::RESTART).into(),
            on_click: Rc::new(move |_window, cx| {
                let _ = this.update(cx, |manager, cx| manager.settings_page.update(cx,|_,cx|{
                    cx.emit(crate::app::window::settings::settings_page::SettingsPageEvent::RequestAppRestart);
                }));
            }),
        }
    }

    /// The `Retry` button of a failure the updater can repeat.
    fn retry_action(&self, cx: &App) -> ToastAction {
        let this = self.this.clone();
        ToastAction {
            label: self.text(cx, keys::COMMON_RETRY).into(),
            on_click: Rc::new(move |_window, cx| {
                let _ = this.update(cx, |manager, cx| manager.retry(cx));
            }),
        }
    }
}
