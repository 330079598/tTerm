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
use gpui_kit::{AnyElement, Context, Entity, WeakEntity, Window};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::connection_context;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::i18n::keys;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::api::upload::discard::{
    SftpDiscardCheckpointDependencies, SftpDiscardCheckpointInput,
    sftp_discard_transfer_checkpoint_service,
};
use tterm_core::sftp::view::transfer::{
    TransferDirection as ViewTransferDirection, TransferDirectionPreference,
};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::app::window::chrome::live_theme::WindowSurfaces;
use crate::app::window::chrome::toast::ToastCenter;
use crate::app::window::remote::sftp_panel;
use crate::app::window::remote::transfer_persistence;
use crate::app::window::tabs::collapsed_panel;
use crate::app::window::tools::{broadcast_panel, command_tools};
use crate::config_state::ConfigState;
use crate::config_state::general::save_transfer_direction_preference;
use crate::locale::Locale;
use crate::sftp_drawer::controller::SftpDrawerController;
use crate::sftp_drawer::controller::transfer_retry::{TransferLifecycleEvent, TransferObserver};
use crate::sftp_drawer::panel::SftpDrawerView;
use crate::transfer_manager::store::TransferJobChange;
use crate::transfer_manager::store::TransferRetry;
use crate::transfer_manager::store::cancel::CancelTarget;
use crate::transfer_manager::{
    CancelHook, CloseHook, DiscardCheckpointHook, PreferenceHook, PrioritizeHook, RetryHook,
    TransferJobChanges, TransferManagerHooks, TransferManagerView, TransferRowsRemoved,
};

/// Builds the window's SFTP drawer, the transfer manager that listens on it,
/// the command library and compose bar, the broadcast manager and the
/// collapsed tabs.
///
/// Every surface outlives the workspace tabs, so it is installed once here
/// with weak handles back to the window. `can_save` tells the collapsed tabs
/// whether they may write the database this window was opened from.
pub(in crate::app::window) fn new_surfaces(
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
    let transfer_manager = new_transfer_manager(
        locale.clone(),
        theme,
        Arc::clone(&services),
        config,
        &sftp_drawer,
        cx,
    );
    cx.observe(&transfer_manager, |_, _, cx| cx.notify())
        .detach();
    cx.subscribe(
        &transfer_manager,
        |prototype, _manager, event: &TransferRowsRemoved, _cx| {
            prototype
                .ui
                .transfer_connections
                .retain(|tab_id, _| event.0.contains(tab_id));
        },
    )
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
    services: Arc<AppServices>,
    config: &Entity<ConfigState>,
    sftp_drawer: &Entity<SftpDrawerView>,
    cx: &mut Context<Prototype>,
) -> Entity<TransferManagerView> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let observer: TransferObserver = Arc::new(move |event| {
        let _ = sender.send(event);
    });
    sftp_drawer.update(cx, |drawer, _| drawer.set_transfer_observer(observer));
    let controller = sftp_drawer.read(cx).controller();
    let discard_controller = Arc::clone(&controller);
    // Cancelling needs no drawer and no tab: the manager's row names the id
    // the service registered, and the controller keeps the operations. A
    // ZMODEM row names the session it ran on instead, because that protocol
    // is cancelled through its own service.
    let cancelling = cx.weak_entity();
    let on_cancel: CancelHook = Rc::new(move |id, target, cx| match target {
        CancelTarget::Sftp => controller.cancel_transfer_by_id(&id),
        CancelTarget::RemoteOperation => controller.cancel_remote_operation(&id),
        CancelTarget::Zmodem { tab_id } => {
            let cancelling = cancelling.clone();
            cx.defer(move |cx| {
                let _ = cancelling.update(cx, |prototype, cx| {
                    prototype.cancel_zmodem_transfer(&tab_id, cx);
                });
            });
        }
    });
    let retrying = cx.weak_entity();
    let on_retry: RetryHook = Rc::new(move |id, target, cx| {
        // Defer so hooks triggered from inside a `Prototype` update (for
        // example, auto-resuming a preempted transfer inside
        // `handle_transfer_sftp_event`) never re-enter `Prototype::update`.
        let retrying = retrying.clone();
        cx.defer(move |cx| {
            let _ = retrying.update(cx, |prototype, cx| {
                prototype.retry_transfer(id, target, cx);
            });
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
    let on_prioritize: PrioritizeHook = Rc::new(|id, _| {
        tterm_core::sftp::internal::api::transfer_scheduler().prioritize(&id);
    });
    let initial_preference = TransferDirectionPreference::from_config_str(
        &config.read(cx).config().sftp_transfer_direction_preference,
    );
    let (preference_tx, preference_rx) = tokio::sync::watch::channel(initial_preference);
    let on_direction_preference: PreferenceHook = Rc::new(move |preference, _| {
        // Running transfers follow the choice at once, and the worker keeps
        // only the last of a rapid series for the file.
        tterm_core::sftp::internal::api::transfer_scheduler().set_direction_preference(preference);
        preference_tx.send_replace(preference);
    });
    let saving_config = config.clone();
    cx.spawn(async move |workspace, cx| {
        let mut receiver = preference_rx;
        while receiver.changed().await.is_ok() {
            if let Err(error) =
                save_transfer_direction_preference(&saving_config, &mut receiver, cx).await
            {
                let restored = saving_config.update(cx, |state, _| {
                    TransferDirectionPreference::from_config_str(
                        &state.config().sftp_transfer_direction_preference,
                    )
                });
                tterm_core::sftp::internal::api::transfer_scheduler()
                    .set_direction_preference(restored);
                let shown = workspace.update(cx, |prototype, cx| {
                    prototype.ui.transfer_manager.update(cx, |manager, cx| {
                        manager.set_direction_preference(restored, cx);
                    });
                    let title = prototype.sftp_text(cx, keys::ERRORS_CONFIG_SAVE_FAILED);
                    prototype.push_toast(ToastVariant::Destructive, title, Some(error), cx);
                });
                if shown.is_err() {
                    return;
                }
            }
        }
    })
    .detach();
    let on_discard_checkpoint =
        make_discard_checkpoint_hook(Arc::clone(&services), discard_controller, cx.weak_entity());
    let manager = cx.new(|cx| {
        let mut view = TransferManagerView::new(
            locale,
            theme,
            TransferManagerHooks {
                on_cancel,
                on_retry,
                on_prioritize: Some(on_prioritize),
                on_direction_preference: Some(on_direction_preference),
                on_discard_checkpoint: Some(on_discard_checkpoint),
                on_close: Some(on_close),
            },
            cx,
        );
        view.set_direction_preference(initial_preference, cx);
        view
    });
    forward_lifecycle(manager.clone(), receiver, cx);
    install_transfer_persistence(manager.clone(), services, cx);
    manager
}

/// Loads unfinished saved transfers and writes later job changes off the UI
/// thread. A database failure leaves the panel usable and is only logged.
fn install_transfer_persistence(
    manager: Entity<TransferManagerView>,
    services: Arc<AppServices>,
    cx: &mut Context<Prototype>,
) {
    let backend = transfer_persistence::active_backend();
    let runtime = services.shared.runtime.clone();
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel::<Vec<TransferJobChange>>();
    cx.subscribe(
        &manager,
        move |_prototype, _manager, event: &TransferJobChanges, _cx| {
            if !event.0.is_empty() {
                let _ = sender.send(event.0.clone());
            }
        },
    )
    .detach();
    let writer_backend = Arc::clone(&backend);
    runtime.spawn(async move {
        while let Some(changes) = receiver.recv().await {
            if let Err(error) =
                transfer_persistence::persist_changes(Arc::clone(&writer_backend), changes).await
            {
                eprintln!("tterm-gpui: {error}");
            }
        }
    });
    let loader = runtime.spawn(async move {
        let jobs = transfer_persistence::load_unfinished(backend).await?;
        if !jobs.is_empty() {
            transfer_persistence::register_restored_jobs(&jobs).await;
        }
        Ok::<_, String>(jobs)
    });
    let loading = manager;
    cx.spawn(async move |workspace, cx| {
        let loaded = match loader.await {
            Ok(Ok(jobs)) => Ok(jobs),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(format!("Transfer job load task failed: {error}")),
        };
        match loaded {
            Ok(jobs) if !jobs.is_empty() => {
                let restored = loading.update(cx, |view, cx| view.restore_jobs(&jobs, cx));
                if restored > 0 {
                    let _ = workspace.update(cx, |_prototype, cx| cx.notify());
                }
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("tterm-gpui: Failed to load transfer jobs: {error}");
            }
        }
    })
    .detach();
}

/// Builds the hook that deletes `.tterm.part` checkpoint files after an
/// explicit cancellation and refreshes the SFTP directory if it is currently
/// showing the cleaned-up upload folder.
fn make_discard_checkpoint_hook(
    services: Arc<AppServices>,
    controller: Arc<SftpDrawerController>,
    discarding: WeakEntity<Prototype>,
) -> DiscardCheckpointHook {
    Rc::new(move |target, cx| {
        let is_upload = matches!(target.direction, ViewTransferDirection::Upload);
        let tab_id = target.tab_id.clone();
        let transfer_id = target.transfer_id.clone();
        let discarding = discarding.clone();
        let services = Arc::clone(&services);
        let controller = Arc::clone(&controller);
        cx.defer(move |cx| {
            let connection = discarding
                .update(cx, |prototype, _| prototype.transfer_connection(&tab_id))
                .ok()
                .flatten();
            if is_upload && connection.is_none() {
                // Leave the stopped owner in place so a later reconnect can
                // still claim its cleanup ticket instead of losing the path.
                eprintln!(
                    "tterm-gpui: Cannot discard upload checkpoint for transfer '{transfer_id}': connection for tab '{tab_id}' is unavailable"
                );
                return;
            }
            let Some(ticket) =
                tterm_core::sftp::internal::transfer::owner::cleanup_ticket(
                    &tab_id,
                    &transfer_id,
                )
            else {
                return;
            };
            let refresh_tab_id = ticket.tab_id().to_owned();
            let refresh_remote_path = ticket.destination().to_owned();
            let refresh_connection = connection.clone();
            let runtime = services.shared.runtime.clone();
            runtime.spawn(async move {
                if let Err(error) = sftp_discard_transfer_checkpoint_service(
                    SftpDiscardCheckpointDependencies {
                        context: connection_context::sftp(&services),
                        prompts: Arc::clone(&services.shared.prompts),
                        secrets: services.shared.secrets.clone(),
                        pool: Arc::clone(&services.sftp.pool),
                    },
                    SftpDiscardCheckpointInput { connection, ticket },
                )
                .await
                {
                    eprintln!("Failed to discard transfer checkpoint: {error}");
                }
                if is_upload && let Some(conn) = refresh_connection {
                    controller.schedule_directory_refresh_for_path(
                        &refresh_tab_id,
                        conn,
                        &refresh_remote_path,
                    );
                }
            });
        });
    })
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
            let cache_tab_id = match &event {
                TransferLifecycleEvent::DownloadFileStarted { tab_id, .. } => Some(tab_id.clone()),
                TransferLifecycleEvent::DownloadBatchStarted(reg) => Some(reg.tab_id.clone()),
                TransferLifecycleEvent::RemoteOpStarted { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            };
            if let Some(tab_id) = cache_tab_id {
                let _ = workspace.update(cx, |prototype, cx| {
                    prototype.cache_transfer_connection(&tab_id, cx);
                });
            }
            manager.update(cx, |view, cx| apply_lifecycle(view, event, cx));
            let notified = workspace.update(cx, |_prototype, cx| cx.notify());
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
    pub(in crate::app::window) fn transfer_trigger(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.trigger_element(cx))
    }

    /// The window-level transfer panel, while it is open.
    pub(in crate::app::window) fn transfer_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.overlay_element(window, cx))
    }

    /// Closes the transfer panel, as Escape does. Returns whether it was open.
    pub(in crate::app::window) fn dismiss_transfer_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.close(window, cx))
    }

    /// Opens or closes the transfer panel via keyboard shortcut.
    pub(in crate::app::window) fn toggle_transfer_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.toggle(window, cx));
        cx.notify();
        true
    }

    /// Folds one SFTP event into the transfer manager's rows.
    ///
    /// The drawer keeps the same events in its own tab state, but it only
    /// shows the active tab. The manager keeps every transfer of the window,
    /// so it hears the events whether or not that drawer is open.
    pub(in crate::app::window) fn handle_transfer_sftp_event(
        &mut self,
        event: &SftpEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab_id) = sftp_event_tab_id(event) {
            self.cache_transfer_connection(tab_id, cx);
        }
        match event {
            SftpEvent::UploadProgress { tab_id, payload } => {
                if let (Some(drawer), Some(remote_path)) = (
                    self.ui.sftp_drawer.as_ref(),
                    self.ui
                        .transfer_manager
                        .read(cx)
                        .remote_path_of(&payload.transfer_id),
                ) {
                    drawer.read(cx).controller().refresh_on_upload_started(
                        tab_id,
                        || self.transfer_connection(tab_id),
                        &payload.transfer_id,
                        &remote_path,
                    );
                }
            }
            SftpEvent::UploadItemComplete { tab_id, payload } => {
                if let Some(drawer) = self.ui.sftp_drawer.as_ref() {
                    let controller = drawer.read(cx).controller();
                    controller.clear_upload_started_refresh(&payload.transfer_id);
                    if payload.success
                        && !payload.skipped
                        && let Some(connection) = self.transfer_connection(tab_id)
                    {
                        controller.schedule_directory_refresh_for_path(
                            tab_id,
                            connection,
                            &payload.remote_path,
                        );
                    }
                }
            }
            _ => {}
        }
        self.ui
            .transfer_manager
            .update(cx, |view, cx| view.handle_sftp_event(event, cx));
    }

    /// Runs one failed, paused, or cancelled transfer again.
    ///
    /// Even if the originating terminal tab has been closed, the cached
    /// connection options allow paused transfers to resume from the window's
    /// transfer panel.
    fn retry_transfer(&mut self, id: String, target: TransferRetry, cx: &mut Context<Self>) {
        let connection = match &target {
            TransferRetry::UploadFile { tab_id, .. }
            | TransferRetry::UploadBatch { tab_id, .. }
            | TransferRetry::DownloadFile { tab_id, .. }
            | TransferRetry::DownloadBatch { tab_id, .. } => self.transfer_connection(tab_id),
        };
        let drawer = self.ui.sftp_drawer.clone();
        let (Some(drawer), Some(connection)) = (drawer, connection) else {
            let message = self.sftp_text(cx, keys::sftp::CONNECTION_REQUIRED);
            self.ui.transfer_manager.update(cx, |view, cx| {
                view.fail_transfer_start(&id, message.clone(), cx);
            });
            self.push_toast(ToastVariant::Destructive, message, None, cx);
            return;
        };
        drawer.update(cx, |drawer, _| {
            drawer.controller().retry_transfer(id, target, connection);
        });
    }

    /// Remembers `tab_id`'s live SSH connection options and host label so
    /// paused transfers can still be identified, resumed, or cleaned up after
    /// the tab is closed.
    fn cache_transfer_connection(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if let Some(connection) = self.live_transfer_connection(tab_id) {
            if let Some(label) = connection_host_label(&connection) {
                self.ui
                    .transfer_manager
                    .update(cx, |view, _| view.set_tab_host(tab_id, label));
            }
            self.ui
                .transfer_connections
                .insert(tab_id.to_owned(), connection);
        }
    }

    /// Live connection options from the currently open tab matching `tab_id`.
    fn live_transfer_connection(&self, tab_id: &str) -> Option<PtyConnectionOptions> {
        self.tabs.ordered().find_map(|(_, tab)| {
            let binding = tab.binding.as_ref()?;
            if binding.tab_id() != tab_id {
                return None;
            }
            binding.sftp_connection()
        })
    }

    /// The connection options for `tab_id`, falling back to cached options if
    /// the tab has already been closed.
    fn transfer_connection(&self, tab_id: &str) -> Option<PtyConnectionOptions> {
        self.live_transfer_connection(tab_id)
            .or_else(|| self.ui.transfer_connections.get(tab_id).cloned())
    }
}

fn connection_host_label(connection: &PtyConnectionOptions) -> Option<String> {
    if let Some(profile) = connection
        .profile_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return Some(profile.to_owned());
    }
    let host = connection
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty())?;
    match connection
        .username
        .as_deref()
        .map(str::trim)
        .filter(|user| !user.is_empty())
    {
        Some(user) => Some(format!("{user}@{host}")),
        None => Some(host.to_owned()),
    }
}

fn sftp_event_tab_id(event: &SftpEvent) -> Option<&str> {
    match event {
        SftpEvent::UploadBatchStart { tab_id, .. }
        | SftpEvent::UploadItemStart { tab_id, .. }
        | SftpEvent::DownloadItemStart { tab_id, .. }
        | SftpEvent::DeleteBatchStart { tab_id, .. } => Some(tab_id.as_str()),
        _ => None,
    }
}
