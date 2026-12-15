//! The transfer manager's place in the window: its title-bar trigger, its
//! floating panel, and the wiring between the SFTP drawer and the manager.
//!
//! A transfer outlives the drawer that started it. Switching tabs or closing
//! the drawer never drops a row, so the manager lives at the window root and
//! hears every registration through the drawer's lifecycle observer, while the
//! service's own events reach it from [`Prototype::handle_sftp_event`].

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Window};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::i18n::keys;
use tterm_core::services::AppServices;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use super::live_theme::WindowSurfaces;
use super::toast::ToastCenter;
use super::{Prototype, broadcast_panel, collapsed_panel, command_tools, sftp_panel};
use crate::config_state::ConfigState;
use crate::locale::Locale;
use crate::sftp_drawer::controller::transfer_retry::{TransferLifecycleEvent, TransferObserver};
use crate::sftp_drawer::panel::SftpDrawerView;
use crate::transfer_manager::store::TransferRetry;
use crate::transfer_manager::store::cancel::CancelTarget;
use crate::transfer_manager::{
    CancelHook, CloseHook, RetryHook, TransferManagerHooks, TransferManagerView,
};

/// Builds the window's SFTP drawer, the transfer manager that listens on it,
/// the command library and compose bar, the broadcast manager and the
/// collapsed tabs.
///
/// Every surface outlives the workspace tabs, so it is installed once here
/// with weak handles back to the window. `can_save` tells the collapsed tabs
/// whether they may write the database this window was opened from.
pub(super) fn new_surfaces(
    locale: Entity<Locale>,
    theme: Theme,
    services: Arc<AppServices>,
    config: &Entity<ConfigState>,
    toast_center: Entity<ToastCenter>,
    can_save: bool,
    cx: &mut Context<Prototype>,
) -> WindowSurfaces {
    let sftp_drawer = sftp_panel::new_drawer(
        locale.clone(),
        theme,
        Arc::clone(&services),
        toast_center,
        cx,
    );
    cx.observe(&sftp_drawer, |_, _, cx| cx.notify()).detach();
    let transfer_manager = new_transfer_manager(locale.clone(), theme, &sftp_drawer, cx);
    cx.observe(&transfer_manager, |_, _, cx| cx.notify())
        .detach();
    let broadcast =
        broadcast_panel::new_surfaces(Arc::clone(&services), locale.clone(), theme, config, cx);
    let tab_icons = config.read(cx).config().tab_icons.clone();
    let collapsed_tabs =
        collapsed_panel::new_surfaces(locale.clone(), theme, tab_icons, &services, can_save, cx);
    let command_tools =
        command_tools::new_surfaces(locale, theme, services, broadcast.manager.clone(), cx);
    WindowSurfaces {
        sftp_drawer,
        transfer_manager,
        command_tools,
        broadcast,
        collapsed_tabs,
    }
}

/// Builds the window's transfer manager and starts listening for the drawer's
/// transfer lifecycle.
fn new_transfer_manager(
    locale: Entity<Locale>,
    theme: Theme,
    sftp_drawer: &Entity<SftpDrawerView>,
    cx: &mut Context<Prototype>,
) -> Entity<TransferManagerView> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let observer: TransferObserver = Arc::new(move |event| {
        let _ = sender.send(event);
    });
    sftp_drawer.update(cx, |drawer, _| drawer.set_transfer_observer(observer));
    let controller = sftp_drawer.read(cx).controller();
    // Cancelling needs no drawer and no tab: the manager's row names the id
    // the service registered, and the controller keeps the operations. A
    // ZMODEM row names the session it ran on instead, because that protocol
    // is cancelled through its own service.
    let cancelling = cx.weak_entity();
    let on_cancel: CancelHook = Rc::new(move |id, target, cx| match target {
        CancelTarget::Sftp => controller.cancel_transfer_by_id(&id),
        CancelTarget::RemoteOperation => controller.cancel_remote_operation(&id),
        CancelTarget::Zmodem { tab_id } => {
            let _ = cancelling.update(cx, |prototype, cx| {
                prototype.cancel_zmodem_transfer(&tab_id, cx);
            });
        }
    });
    let retrying = cx.weak_entity();
    let on_retry: RetryHook = Rc::new(move |id, target, cx| {
        let _ = retrying.update(cx, |prototype, cx| {
            prototype.retry_transfer(id, target, cx);
        });
    });
    let closing = cx.weak_entity();
    let on_close: CloseHook = Rc::new(move |window, cx| {
        // The panel can be closed from a key handler that already updates the
        // window, so the focus move waits until that update finishes.
        let closing = closing.clone();
        window.defer(cx, move |window, cx| {
            let _ = closing.update(cx, |prototype, cx| {
                prototype.focus_active_pane(window, cx);
            });
        });
    });
    let manager = cx.new(|cx| {
        TransferManagerView::new(
            locale,
            theme,
            TransferManagerHooks {
                on_cancel,
                on_retry,
                on_close: Some(on_close),
            },
            cx,
        )
    });
    forward_lifecycle(manager.clone(), receiver, cx);
    manager
}

/// Moves each lifecycle event onto the UI thread and into the manager.
fn forward_lifecycle(
    manager: Entity<TransferManagerView>,
    mut receiver: UnboundedReceiver<TransferLifecycleEvent>,
    cx: &mut Context<Prototype>,
) {
    let workspace = cx.weak_entity();
    cx.spawn(async move |_, cx| {
        while let Some(event) = receiver.recv().await {
            manager.update(cx, |view, cx| apply_lifecycle(view, event, cx));
            let notified = workspace.update(cx, |_, cx| cx.notify());
            if notified.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Folds one lifecycle event into the manager's rows.
fn apply_lifecycle(
    view: &mut TransferManagerView,
    event: TransferLifecycleEvent,
    cx: &mut Context<TransferManagerView>,
) {
    match event {
        TransferLifecycleEvent::DownloadFileStarted {
            id,
            tab_id,
            file_name,
            remote_path,
            local_path,
        } => {
            view.register_download_file(&id, &tab_id, &file_name, &remote_path, &local_path, cx);
        }
        TransferLifecycleEvent::DownloadBatchStarted(registration) => {
            view.register_download_batch(registration, cx);
        }
        TransferLifecycleEvent::DownloadFinished { id, outcome } => {
            view.finish_download(&id, outcome, cx);
        }
        TransferLifecycleEvent::RemoteOpStarted {
            id,
            tab_id,
            direction,
            file_name,
            remote_path,
        } => {
            view.register_remote_operation(&id, &tab_id, direction, &file_name, &remote_path, cx);
        }
        TransferLifecycleEvent::RemoteOpFinished { id, outcome } => {
            view.finish_remote_operation(&id, outcome, cx);
        }
    }
}

impl Prototype {
    /// The title-bar transfer button, or `None` while nothing transferred.
    pub(super) fn transfer_trigger(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.trigger_element(cx))
    }

    /// The window-level transfer panel, while it is open.
    pub(super) fn transfer_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.overlay_element(window, cx))
    }

    /// Closes the transfer panel, as Escape does. Returns whether it was open.
    pub(super) fn dismiss_transfer_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.close(window, cx))
    }

    /// Folds one SFTP event into the transfer manager's rows.
    ///
    /// The drawer keeps the same events in its own tab state, but it only
    /// shows the active tab. The manager keeps every transfer of the window,
    /// so it hears the events whether or not that drawer is open.
    pub(super) fn handle_transfer_sftp_event(&mut self, event: &SftpEvent, cx: &mut Context<Self>) {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.handle_sftp_event(event, cx));
    }

    /// Runs one failed or cancelled transfer again.
    ///
    /// The tab may be gone, or no longer an SSH session, so a retry without a
    /// connection reports why instead of running against nothing.
    fn retry_transfer(&mut self, id: String, target: TransferRetry, cx: &mut Context<Self>) {
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        let tab_id = match &target {
            TransferRetry::UploadFile { tab_id, .. }
            | TransferRetry::UploadBatch { tab_id, .. }
            | TransferRetry::DownloadFile { tab_id, .. }
            | TransferRetry::DownloadBatch { tab_id, .. } => tab_id,
        };
        let Some(connection) = self.transfer_connection(tab_id) else {
            let title = self.sftp_text(cx, keys::sftp::CONNECTION_REQUIRED);
            self.push_toast(ToastVariant::Destructive, title, None, cx);
            return;
        };
        drawer.update(cx, |drawer, _| {
            drawer.controller().retry_transfer(id, target, connection);
        });
    }

    /// The connection options the tab whose binding names `tab_id` was opened
    /// with.
    fn transfer_connection(&self, tab_id: &str) -> Option<PtyConnectionOptions> {
        self.tabs.ordered().find_map(|(_, tab)| {
            let binding = tab.binding.as_ref()?;
            if binding.tab_id() != tab_id {
                return None;
            }
            binding.sftp_connection()
        })
    }
}
