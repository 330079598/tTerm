//! The production bridge between the core's background policy and GPUI.
//!
//! The core calls `Tray` and `MainWindow` from worker threads. This module
//! turns those calls into queues that are applied on the GPUI application
//! thread, where the native tray icon and the window live. A tray action is
//! handed back to the same core close and quit policy, so the unsaved-file and
//! running-tunnel checks stay in one place.
//!
//! The close policy reads the tray on the core's threads, but the icon and the
//! window belong to the application thread. A queued hide therefore confirms
//! the icon is still installed when it runs, and Windows reaches the native
//! window through GPUI's own handle instead of looking it up by title.

use std::sync::Arc;

use gpui_kit::{AnyWindowHandle, App, Entity, FocusHandle, WeakFocusHandle, Window};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tterm_core::app_context;
use tterm_core::background::{CloseBehaviorState, apply_close_policy, apply_tray_config};
use tterm_core::config::AppConfig;
use tterm_core::core::blocking::run_blocking;
use tterm_core::services::AppServices;
use tterm_platform::PlatformFuture;
use tterm_platform::tray::Tray;
use tterm_platform::window::{MainWindow, NativeHandles, WindowHost};
#[cfg(windows)]
use windows::Win32::Foundation::HWND;

use super::super::Prototype;
use crate::app::native_tray::{self, TrayHandle, TrayHost};
use crate::app_window::Platform;
use crate::config_state::ConfigState;

/// What the core cannot do itself on a background thread: act on the window.
pub(in crate::app::window) enum WindowCommand {
    /// `tray_present` is the core's view when it queued the command; the
    /// window host confirms it again before hiding.
    SendToBackground {
        tray_present: bool,
    },
    ShowAndFocus,
    RevealForPrompt,
    SetAttention(bool),
    /// Runs a client task with the live native window handles on the GPUI
    /// thread, where a native dialog or drag is allowed to use them.
    DispatchNative(Box<dyn FnOnce(Result<NativeHandles, String>) + Send>),
    SaveBeforeUpdate(oneshot::Sender<Result<(), String>>),
}

/// The `MainWindow` adapter injected into the core services.
pub(in crate::app::window) struct WindowRelay {
    commands: UnboundedSender<WindowCommand>,
}

impl WindowRelay {
    fn send(&self, command: WindowCommand) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "The GPUI window is no longer running".to_string())
    }
}

// SAFETY: the relay only queues the task, and the GPUI window command task runs
// it on the application thread with handles resolved from the live window.
unsafe impl WindowHost for WindowRelay {
    fn dispatch(
        &self,
        task: Box<dyn FnOnce(Result<NativeHandles, String>) + Send>,
    ) -> Result<(), String> {
        self.send(WindowCommand::DispatchNative(task))
    }
}

impl MainWindow for WindowRelay {
    fn save_before_update(&self) -> PlatformFuture<'_, ()> {
        let commands = self.commands.clone();
        Box::pin(async move {
            let (reply, outcome) = oneshot::channel();
            commands
                .send(WindowCommand::SaveBeforeUpdate(reply))
                .map_err(|_| "The GPUI window is no longer running".to_string())?;
            outcome
                .await
                .map_err(|_| "The GPUI window did not answer the save request".to_string())?
        })
    }

    fn send_to_background(&self, tray_present: bool) -> Result<(), String> {
        self.send(WindowCommand::SendToBackground { tray_present })
    }

    fn show_and_focus(&self) -> Result<(), String> {
        self.send(WindowCommand::ShowAndFocus)
    }

    fn reveal_for_prompt(&self) -> Result<(), String> {
        self.send(WindowCommand::RevealForPrompt)
    }

    fn set_attention(&self, attention: bool) -> Result<(), String> {
        self.send(WindowCommand::SetAttention(attention))
    }
}

/// The native adapters the runtime injects before the window exists.
pub(crate) struct PlatformAdapters {
    pub(crate) tray: Arc<dyn Tray>,
    pub(crate) main_window: Arc<dyn MainWindow>,
    pub(crate) window_host: Arc<dyn WindowHost>,
}

/// Native objects that must be driven from the GPUI application thread.
pub(crate) struct ProductionBridge {
    pub(in crate::app::window) window_commands: UnboundedReceiver<WindowCommand>,
    pub(in crate::app::window) tray_host: TrayHost,
    pub(in crate::app::window) tray_actions: UnboundedReceiver<String>,
    pub(in crate::app::window) tray: Arc<TrayHandle>,
}

/// Creates the production adapters and the queues their host must drive.
///
/// No native icon is created here. The tray host applies the first menu only
/// after `install` runs inside the GPUI event loop. Tests use the runtime's
/// unavailable adapters instead and never call this function.
pub(crate) fn production_platform() -> (PlatformAdapters, ProductionBridge) {
    let (actions, tray_actions) = mpsc::unbounded_channel();
    let (handle, tray_host) = native_tray::channel(actions);
    let tray = Arc::new(handle);
    let (commands, window_commands) = mpsc::unbounded_channel();
    let relay = Arc::new(WindowRelay { commands });
    let main_window: Arc<dyn MainWindow> = relay.clone();
    let window_host: Arc<dyn WindowHost> = relay;

    (
        PlatformAdapters {
            tray: tray.clone(),
            main_window,
            window_host,
        },
        ProductionBridge {
            window_commands,
            tray_host,
            tray_actions,
            tray,
        },
    )
}

/// Starts the two foreground queues after the main window exists.
pub(in crate::app::window) fn install(
    cx: &mut App,
    handle: AnyWindowHandle,
    root: Entity<Prototype>,
    bridge: ProductionBridge,
) {
    let ProductionBridge {
        window_commands,
        mut tray_host,
        mut tray_actions,
        tray,
    } = bridge;
    install_window_commands(cx, handle, root.clone(), Arc::clone(&tray), window_commands);
    #[cfg(windows)]
    redraw_tray_on_appearance_change(cx, handle, Arc::clone(&tray));

    cx.spawn(async move |_| {
        while let Some(command) = tray_host.recv().await {
            tray_host.apply(command);
            if let Some(error) = tray.take_error() {
                eprintln!("tterm-gpui: failed to apply a tray command: {error}");
            }
        }
    })
    .detach();

    let services = root.read(cx).factory.sessions.services();
    cx.spawn(async move |_| {
        while let Some(action) = tray_actions.recv().await {
            handle_tray_action(&services, &action);
        }
    })
    .detach();
}

/// Redraws the tray icon whenever Windows switches between light and dark, so
/// the crab keeps contrasting with the taskbar. The window lives as long as
/// the application, and so does the observer.
#[cfg(windows)]
fn redraw_tray_on_appearance_change(cx: &mut App, handle: AnyWindowHandle, tray: Arc<TrayHandle>) {
    let observed = handle.update(cx, |_, window, _| {
        window
            .observe_window_appearance(move |_, _| {
                if let Err(error) = tray.refresh_icon() {
                    eprintln!("tterm-gpui: failed to redraw the tray icon: {error}");
                }
            })
            .detach();
    });
    if let Err(error) = observed {
        eprintln!("tterm-gpui: failed to follow the system appearance for the tray: {error}");
    }
}

/// Applies a tray action through the core's shared close, quit and tunnel
/// policy, including the unuploaded-file blockers.
fn handle_tray_action(services: &Arc<AppServices>, action: &str) {
    if action == native_tray::HOVER_ACTION {
        let tooltip = tterm_core::background::tray::tooltip(
            &services.session.ptys,
            &services.app.tunnels,
            &services.app.tray,
        );
        if let Err(error) = services.shared.platform.tray.set_tooltip(tooltip) {
            eprintln!("tterm-gpui: failed to refresh the tray tooltip: {error}");
        }
        tterm_core::background::tray::refresh_tunnels(&app_context::tray(services));
        return;
    }
    let context = app_context::background(
        services,
        tterm_core::sftp::internal::api::external::unuploaded_files(&services.sftp.external_edit),
    );
    tterm_core::background::tray::handle_action(context, app_context::tunnel(services), action);
}

/// The window state the foreground command task owns.
struct MainWindowState {
    handle: AnyWindowHandle,
    root: Entity<Prototype>,
    /// The tray the core sees, checked again when a hide request runs.
    tray: Arc<TrayHandle>,
    backgrounded: bool,
    restore_focus: Option<WeakFocusHandle>,
    /// Whether this process hid the window to the tray. The native handle is
    /// resolved from the live window on restore and never kept here.
    #[cfg(windows)]
    hidden_to_tray: bool,
}

impl MainWindowState {
    fn apply(&mut self, command: WindowCommand, cx: &mut App) {
        let handle = self.handle;
        let root = self.root.clone();
        let tray = Arc::clone(&self.tray);
        let backgrounded = &mut self.backgrounded;
        let saved_focus = &mut self.restore_focus;
        #[cfg(windows)]
        let hidden_to_tray = &mut self.hidden_to_tray;

        let _ = handle.update(cx, |_, window, cx| match command {
            WindowCommand::SendToBackground { tray_present } => {
                *backgrounded = true;
                *saved_focus = window.focused(cx).map(|focus| focus.downgrade());
                // The core read the icon when it queued the command. The icon
                // can be removed while the command waits, and hiding without a
                // way back would strand the window.
                let tray = TrayAvailability {
                    queued: tray_present,
                    live: tray.is_present(),
                };
                match background_action(Platform::current(), tray) {
                    BackgroundAction::HideToTray => {
                        #[cfg(target_os = "macos")]
                        cx.hide();
                        #[cfg(windows)]
                        match hide_on_windows(window) {
                            Ok(()) => *hidden_to_tray = true,
                            Err(error) => {
                                eprintln!(
                                    "tterm-gpui: failed to hide the window to the tray: {error}"
                                );
                                window.minimize_window();
                            }
                        }
                        #[cfg(not(any(target_os = "macos", windows)))]
                        window.minimize_window();
                    }
                    BackgroundAction::Minimize => window.minimize_window(),
                }
            }
            WindowCommand::ShowAndFocus => {
                *backgrounded = false;
                #[cfg(windows)]
                restore_window(window, cx, hidden_to_tray);
                #[cfg(not(windows))]
                restore_window(window, cx);
                restore_focus(&root, window, cx, saved_focus);
            }
            WindowCommand::RevealForPrompt => {
                if *backgrounded || !window.is_visible() {
                    *backgrounded = false;
                    #[cfg(windows)]
                    restore_window(window, cx, hidden_to_tray);
                    #[cfg(not(windows))]
                    restore_window(window, cx);
                    restore_focus(&root, window, cx, saved_focus);
                    let badge = root
                        .read(cx)
                        .factory
                        .sessions
                        .services()
                        .shared
                        .platform
                        .badge
                        .clone();
                    tterm_core::notification::badge::restore(badge.as_ref());
                }
            }
            WindowCommand::SetAttention(attention) => {
                if let Err(error) = tray.set_attention(attention) {
                    eprintln!("tterm-gpui: failed to update the tray attention mark: {error}");
                }
            }
            WindowCommand::DispatchNative(task) => task(window_handles(window)),
            WindowCommand::SaveBeforeUpdate(reply) => {
                let geometry = root.read(cx).ui.geometry.clone();
                let (latest, queue) = {
                    let geometry = geometry.read(cx);
                    (geometry.latest(), geometry.queue())
                };
                cx.spawn(async move |_| {
                    let result = match latest {
                        Some(latest) => queue.flush(latest).await,
                        None => Ok(()),
                    };
                    let _ = reply.send(result);
                })
                .detach();
            }
        });
    }
}

/// What closing to the background should do on this platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackgroundAction {
    HideToTray,
    Minimize,
}

/// What the core saw when it queued a background request and what the tray
/// host reports when the request runs.
///
/// The two can disagree: a close that waits for a save keeps its queued
/// command in the channel while a config change removes the icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TrayAvailability {
    queued: bool,
    live: bool,
}

impl TrayAvailability {
    /// Whether an icon is installed now to bring the window back after hiding
    /// it. The request's own view is not enough on its own.
    fn can_restore(self) -> bool {
        self.queued && self.live
    }
}

/// macOS and Windows can hide the real window while a usable tray exists.
/// Linux uses the window manager's minimize, which is always recoverable.
fn background_action(platform: Platform, tray: TrayAvailability) -> BackgroundAction {
    if tray.can_restore() && matches!(platform, Platform::MacOs | Platform::Windows) {
        BackgroundAction::HideToTray
    } else {
        BackgroundAction::Minimize
    }
}

#[cfg(windows)]
fn restore_window(window: &mut Window, _cx: &mut App, hidden_to_tray: &mut bool) {
    if *hidden_to_tray {
        // Keep the flag when showing fails so a later request retries instead
        // of leaving the window hidden with no record of it.
        match show_on_windows(window) {
            Ok(()) => *hidden_to_tray = false,
            Err(error) => {
                eprintln!("tterm-gpui: failed to restore the hidden window: {error}");
            }
        }
    }
    window.activate_window();
}

#[cfg(not(windows))]
fn restore_window(window: &mut Window, cx: &mut App) {
    match Platform::current() {
        Platform::MacOs => {
            cx.activate(true);
            window.activate_window();
        }
        Platform::Windows | Platform::Linux => window.activate_window(),
    }
}

/// Focuses the element that had focus before hiding, or the active pane when
/// that element no longer exists.
fn restore_focus(
    root: &Entity<Prototype>,
    window: &mut Window,
    cx: &mut App,
    saved_focus: &mut Option<WeakFocusHandle>,
) {
    if let Some(focus) = saved_focus.take().and_then(|focus| focus.upgrade()) {
        focus.focus(window, cx);
        return;
    }
    root.update(cx, |prototype, cx| {
        let focus: FocusHandle = prototype.tabs.active().view.read(cx).focus_handle();
        focus.focus(window, cx);
    });
}

/// Applies one background config change only when the close behavior or the
/// tray language moved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app::window) struct AppliedBackgroundConfig {
    close_behavior: Option<String>,
    language: Option<String>,
}

impl AppliedBackgroundConfig {
    fn from_config(config: &AppConfig) -> Self {
        Self {
            close_behavior: Some(config.close_behavior.clone()),
            language: Some(config.language.clone()),
        }
    }

    fn take_change(&mut self, config: &AppConfig) -> Option<AppConfig> {
        if self.close_behavior.as_deref() == Some(config.close_behavior.as_str())
            && self.language.as_deref() == Some(config.language.as_str())
        {
            return None;
        }
        *self = Self::from_config(config);
        Some(config.clone())
    }
}

/// Applies the tray side of one background config. Production applies the core
/// tray policy; tests inject a recorder so no native icon or database is
/// touched.
type TrayApply = Arc<dyn Fn(&AppConfig) + Send + Sync>;

/// The single FIFO queue that rebuilds the tray off the GPUI thread.
///
/// The close policy is published on the GPUI thread as soon as a change
/// arrives, while its tray rebuild waits here. One consumer keeps the rebuilds
/// in order: a slow earlier update must not finish after a newer one and leave
/// the icon showing the older language.
struct TrayQueue {
    configs: UnboundedSender<AppConfig>,
    close: Arc<CloseBehaviorState>,
}

impl TrayQueue {
    fn new(close: Arc<CloseBehaviorState>, configs: UnboundedSender<AppConfig>) -> Self {
        Self { configs, close }
    }

    /// Starts the production queue whose consumer applies the core tray policy.
    fn spawn(services: &Arc<AppServices>) -> Self {
        let close = Arc::clone(&services.app.close_behavior);
        let runtime = services.shared.runtime.clone();
        let services = Arc::clone(services);
        let apply: TrayApply =
            Arc::new(move |config| apply_tray_config(&app_context::tray(&services), config));
        Self::new(close, spawn_tray_queue(runtime, apply))
    }

    /// Publishes the new close policy and appends the tray work after every
    /// earlier change.
    fn submit(&self, config: AppConfig) {
        apply_close_policy(&self.close, &config);
        let _ = self.configs.send(config);
    }
}

/// Starts the one task that applies tray configs in submission order.
fn spawn_tray_queue(
    runtime: tokio::runtime::Handle,
    apply: TrayApply,
) -> UnboundedSender<AppConfig> {
    let (configs, mut queue) = mpsc::unbounded_channel();
    runtime.spawn(async move {
        while let Some(config) = queue.recv().await {
            let apply = Arc::clone(&apply);
            let result = run_blocking(move || {
                apply(&config);
                Ok(())
            })
            .await;
            if let Err(error) = result {
                eprintln!("tterm-gpui: failed to apply the background config: {error}");
            }
        }
    });
    configs
}

/// Applies the startup config before the event loop runs.
///
/// The policy is published synchronously so the first close already sees the
/// saved behavior. The tray rebuild still runs on a blocking worker, and
/// waiting for it keeps it from overlapping the observer's queue, which does
/// not exist yet.
pub(in crate::app::window) fn apply_startup_background_config(
    services: &Arc<AppServices>,
    config: &AppConfig,
) {
    apply_close_policy(&services.app.close_behavior, config);
    let runtime = services.shared.runtime.clone();
    let tray_services = Arc::clone(services);
    let tray_config = config.clone();
    let integration_services = Arc::clone(services);
    let integration_config = config.clone();
    runtime.block_on(async move {
        let result = run_blocking(move || {
            apply_tray_config(&app_context::tray(&tray_services), &tray_config);
            Ok(())
        })
        .await;
        if let Err(error) = result {
            eprintln!("tterm-gpui: failed to apply the startup background config: {error}");
        }
        tterm_core::system_integration::apply_config(
            &integration_services.shared.platform.integration,
            &integration_config,
        )
        .await;
    });
}

/// Watches the live configuration for close-behavior and language changes.
pub(in crate::app::window) fn install_config_observer(
    cx: &mut App,
    config: Entity<ConfigState>,
    services: Arc<AppServices>,
) {
    let queue = TrayQueue::spawn(&services);
    let integration_services = Arc::clone(&services);
    let mut applied = AppliedBackgroundConfig::from_config(config.read(cx).config());
    cx.observe(&config, move |config, cx| {
        let snapshot = config.read(cx).config().clone();
        let language_changed = applied.language.as_deref() != Some(snapshot.language.as_str());
        if let Some(config) = applied.take_change(&snapshot) {
            queue.submit(config.clone());
            if language_changed {
                let services = Arc::clone(&integration_services);
                let runtime = services.shared.runtime.clone();
                runtime.spawn(async move {
                    tterm_core::system_integration::apply_config(
                        &services.shared.platform.integration,
                        &config,
                    )
                    .await;
                });
            }
        }
    })
    .detach();
}

/// The live native handles of a GPUI window, resolved on every use.
///
/// A title is not an identity: the terminal can rename this window and
/// another window can carry the same title, while a handle kept across
/// commands can outlive the window it named.
#[cfg(any(windows, target_os = "macos"))]
fn window_handles(window: &Window) -> Result<NativeHandles, String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = <Window as HasWindowHandle>::window_handle(window)
        .map_err(|error| format!("the GPUI window has no native handle: {error}"))?;
    match handle.as_raw() {
        #[cfg(windows)]
        RawWindowHandle::Win32(handle) => Ok(NativeHandles {
            view: 0,
            hwnd: handle.hwnd.get(),
        }),
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(handle) => Ok(NativeHandles {
            view: handle.ns_view.as_ptr() as usize,
            hwnd: 0,
        }),
        _ => Err("the GPUI window has no supported native handle".to_string()),
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn window_handles(_window: &Window) -> Result<NativeHandles, String> {
    Err("Native dragging is not supported on this platform.".to_string())
}

/// The live Win32 handle of a GPUI window.
///
/// Resolved from the window on every use. A title is not an identity: the
/// terminal can rename this window and another window can carry the same
/// title, while a handle kept across commands can outlive the window it named.
#[cfg(windows)]
fn window_hwnd(window: &Window) -> Result<HWND, String> {
    use std::ffi::c_void;

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = <Window as HasWindowHandle>::window_handle(window)
        .map_err(|error| format!("the GPUI window has no native handle: {error}"))?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut c_void)),
        _ => Err("the GPUI window is not a Win32 window".to_string()),
    }
}

/// Hides the live Win32 window GPUI is updating.
#[cfg(windows)]
fn hide_on_windows(window: &Window) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_HIDE, ShowWindow};

    let hwnd = window_hwnd(window)?;
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    if unsafe { IsWindowVisible(hwnd).as_bool() } {
        return Err("the window is still visible after hiding it".to_string());
    }
    Ok(())
}

/// Shows the live Win32 window GPUI is updating and brings it forward.
#[cfg(windows)]
fn show_on_windows(window: &Window) -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
    };

    let hwnd = window_hwnd(window)?;
    let command = if unsafe { IsIconic(hwnd).as_bool() } {
        SW_RESTORE
    } else {
        SW_SHOW
    };
    unsafe {
        let _ = ShowWindow(hwnd, command);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

fn install_window_commands(
    cx: &mut App,
    handle: AnyWindowHandle,
    root: Entity<Prototype>,
    tray: Arc<TrayHandle>,
    mut commands: UnboundedReceiver<WindowCommand>,
) {
    let mut state = MainWindowState {
        handle,
        root,
        tray,
        backgrounded: false,
        restore_focus: None,
        #[cfg(windows)]
        hidden_to_tray: false,
    };
    cx.spawn(async move |cx| {
        while let Some(command) = commands.recv().await {
            cx.update(|cx| state.apply(command, cx));
        }
    })
    .detach();
}

#[cfg(test)]
mod tests;
