//! The native tray icon the GPUI client installs from its application thread.
//!
//! The platform rules where an icon may live decide the shape of this module.
//! macOS needs a running `NSApplication` on the main thread before an
//! `NSStatusItem` exists, and Windows needs a running message loop; creating
//! one earlier is what makes fullscreen apps misbehave. No caller therefore
//! touches the native icon directly. [`TrayHandle`] can be cloned into any
//! thread and only queues [`HostCommand`] values, while the [`TrayHost`] that
//! owns the icon stays on the application thread, where the caller drives it
//! with [`TrayHost::recv`] and [`TrayHost::apply`] once the event loop runs.
//!
//! Clicks and menu choices leave the process through the platform's own
//! channels. tray-icon and muda allow installing those handlers once per
//! process, so the handlers installed by [`channel`] read the newest actions
//! queue from a process-wide slot instead of capturing one.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
#[cfg(not(target_os = "linux"))]
use tray_icon::TrayIconBuilder;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};
use tterm_platform::tray::{MenuEntry, Tray, TrayModel};

/// The action a left click sends; it is the id the client's tray policy
/// already handles as "bring the window back".
const SHOW_ACTION: &str = "tray-show";

/// The quit action the core handles.
const QUIT_ACTION: &str = "tray-quit";

/// The only top-level actions the native menu can realize today. Every other
/// model row would open a view or run an action this client does not wire up.
const REALIZABLE_ACTIONS: [&str; 2] = [SHOW_ACTION, QUIT_ACTION];

/// The application icon, embedded so a moved install directory cannot leave
/// the tray icon without art.
#[cfg(not(target_os = "linux"))]
const ICON_PNG: &[u8] = include_bytes!("../../../../src-tauri/icons/32x32.png");

/// One change the application thread applies to the native tray icon.
pub enum HostCommand {
    /// Installs the icon with this menu, or replaces the menu of the icon that
    /// is already installed.
    Present(TrayModel),
    /// Removes the icon until the next [`HostCommand::Present`].
    Remove,
    /// Sets the tooltip on the installed icon and on every icon created later.
    SetTooltip(String),
    /// Runs a closure on the application thread.
    Dispatch(Box<dyn FnOnce() + Send>),
}

/// What the handle can report without waiting for the application thread.
#[derive(Default)]
struct Shared {
    /// Whether the last applied `Present` succeeded and no removal is pending.
    present: AtomicBool,
    /// The last failure the application thread could not return to a caller.
    error: Mutex<Option<String>>,
}

impl Shared {
    fn record_error(&self, error: String) {
        *self
            .error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error);
    }

    fn take_error(&self) -> Option<String> {
        self.error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }
}

/// The actions queue clicks and menu choices are forwarded to. The handlers
/// are process-wide, so the newest channel owns it.
static ACTIONS: Mutex<Option<UnboundedSender<String>>> = Mutex::new(None);
static FORWARDING: Once = Once::new();

/// Creates the handle and the host that applies what the handle queues.
///
/// No native icon is created here. The caller creates the channel before the
/// event loop starts and applies the first `Present` only after it runs.
pub fn channel(actions: UnboundedSender<String>) -> (TrayHandle, TrayHost) {
    let (commands, receiver) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared::default());
    forward_events_to(actions);
    (
        TrayHandle {
            commands,
            shared: shared.clone(),
        },
        TrayHost {
            commands: receiver,
            shared,
            icon: None,
            tooltip: None,
        },
    )
}

/// The delivery end of the tray, cloneable into any thread.
#[derive(Clone)]
pub struct TrayHandle {
    commands: UnboundedSender<HostCommand>,
    shared: Arc<Shared>,
}

impl TrayHandle {
    /// Queues the menu the application prepared.
    ///
    /// The handle reports presence only once the host has applied it.
    pub fn present(&self, model: TrayModel) -> Result<(), String> {
        Tray::present(self, model)
    }

    /// Queues the removal and stops reporting an icon as present immediately.
    pub fn remove(&self) -> Result<(), String> {
        Tray::remove(self)
    }

    /// Queues a tooltip for the installed icon and for every later one.
    pub fn set_tooltip(&self, text: String) -> Result<(), String> {
        Tray::set_tooltip(self, text)
    }

    /// Queues a closure the host runs on the application thread.
    pub fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        Tray::dispatch(self, task)
    }

    /// Whether the last applied `Present` succeeded, excluding a queued
    /// removal.
    pub fn is_present(&self) -> bool {
        Tray::is_present(self)
    }

    /// Takes the failure the host could not return to a caller.
    pub fn take_error(&self) -> Option<String> {
        self.shared.take_error()
    }

    fn send(&self, command: HostCommand) -> Result<(), String> {
        self.commands
            .send(command)
            .map_err(|_| "The tray host is no longer running".to_string())
    }
}

impl Tray for TrayHandle {
    fn dispatch(&self, task: Box<dyn FnOnce() + Send>) -> Result<(), String> {
        self.send(HostCommand::Dispatch(task))
    }

    fn present(&self, model: TrayModel) -> Result<(), String> {
        self.send(HostCommand::Present(model))
    }

    fn remove(&self) -> Result<(), String> {
        // Clearing first makes the GUI minimize as soon as removal is queued,
        // even before the host applies it.
        self.shared.present.swap(false, Ordering::SeqCst);
        self.send(HostCommand::Remove)
    }

    fn is_present(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            // tray-icon's Linux backend only shows an icon when a
            // StatusNotifier watcher owns the bus name. Nothing here can
            // prove that watcher exists, so reporting an icon as present
            // would let the window hide with no way back. Linux therefore
            // always follows the minimize path.
            false
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.shared.present.load(Ordering::SeqCst)
        }
    }

    fn set_tooltip(&self, text: String) -> Result<(), String> {
        self.send(HostCommand::SetTooltip(text))
    }
}

/// The native end of the tray, owned by the thread that runs the event loop.
pub struct TrayHost {
    commands: UnboundedReceiver<HostCommand>,
    shared: Arc<Shared>,
    /// The installed icon; dropping it removes it from the system tray.
    icon: Option<TrayIcon>,
    /// The tooltip the next icon is created with.
    tooltip: Option<String>,
}

impl TrayHost {
    /// Waits for the next command to apply.
    pub async fn recv(&mut self) -> Option<HostCommand> {
        self.commands.recv().await
    }

    /// Applies one command on the calling thread, which must be the
    /// application thread, and records every failure it cannot return.
    pub fn apply(&mut self, command: HostCommand) {
        match command {
            HostCommand::Present(model) => self.present(model),
            HostCommand::Remove => self.remove(),
            HostCommand::SetTooltip(text) => self.set_tooltip(text),
            HostCommand::Dispatch(task) => task(),
        }
    }

    fn present(&mut self, model: TrayModel) {
        let rows = realizable_rows(&model.entries);
        #[cfg(target_os = "linux")]
        {
            // Build the same menu so menu policy stays identical everywhere,
            // but never create the native icon: without a proven
            // StatusNotifier watcher it would not appear, and presence would
            // be a lie that hides the window unreachably.
            if let Err(error) = build_menu(&rows) {
                self.shared.record_error(error);
            }
            self.shared.present.store(false, Ordering::SeqCst);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let menu = match build_menu(&rows) {
                Ok(menu) => menu,
                Err(error) => return self.shared.record_error(error),
            };
            if let Some(icon) = self.icon.as_ref() {
                // Replacing the menu keeps the installed icon, and with it the
                // placement the user gave it.
                icon.set_menu(Some(Box::new(menu)));
            } else {
                match self.create(menu) {
                    Ok(icon) => self.icon = Some(icon),
                    Err(error) => return self.shared.record_error(error),
                }
            }
            self.shared.present.store(true, Ordering::SeqCst);
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn create(&self, menu: Menu) -> Result<TrayIcon, String> {
        let mut builder = TrayIconBuilder::new()
            .with_icon(icon()?)
            .with_menu(Box::new(menu))
            // macOS menu bar items open their menu with the left click. On the
            // other platforms the left click asks the application for the
            // window and the menu opens on the right click.
            .with_menu_on_left_click(cfg!(target_os = "macos"));
        if let Some(tooltip) = self.tooltip.as_deref() {
            builder = builder.with_tooltip(tooltip);
        }
        builder
            .build()
            .map_err(|error| format!("Failed to create the tray icon: {error}"))
    }

    fn remove(&mut self) {
        // Dropping the icon is what removes it from the system tray.
        self.icon = None;
        self.shared.present.swap(false, Ordering::SeqCst);
    }

    fn set_tooltip(&mut self, text: String) {
        if let Some(icon) = self.icon.as_ref()
            && let Err(error) = icon.set_tooltip(Some(text.as_str()))
        {
            self.shared
                .record_error(format!("Failed to set the tray tooltip: {error}"));
        }
        // The next icon is created with the tooltip even when no icon could
        // take it now.
        self.tooltip = Some(text);
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        // The icon lives exactly as long as the host that created it, so the
        // drop removes it from the system tray.
        self.icon = None;
        self.shared.present.swap(false, Ordering::SeqCst);
    }
}

/// Points the process-wide tray handlers at the newest host's actions queue.
///
/// The handlers are installed once, so the queue is read from [`ACTIONS`]
/// rather than captured by them.
fn forward_events_to(actions: UnboundedSender<String>) {
    *ACTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(actions);
    FORWARDING.call_once(|| {
        TrayIconEvent::set_event_handler(Some(|event| {
            if let Some(action) = tray_action(&event) {
                forward(action);
            }
        }));
        MenuEvent::set_event_handler(Some(|event| forward(menu_action(&event))));
    });
}

fn forward(action: String) {
    if let Some(actions) = ACTIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        let _ = actions.send(action);
    }
}

/// The action one tray icon event sends, if the application handles it.
fn tray_action(event: &TrayIconEvent) -> Option<String> {
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => Some(SHOW_ACTION.to_string()),
        _ => None,
    }
}

/// The action one menu event sends: the id the client gave the entry.
fn menu_action(event: &MenuEvent) -> String {
    event.id().0.clone()
}

/// One top-level row the native menu can realize.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrayRow {
    id: String,
    label: String,
    enabled: bool,
}

/// Selects the top-level rows whose actions this client actually handles.
///
/// The core model also carries tunnel rows, an update check and separators.
/// Showing them before their handlers exist would offer entries that do
/// nothing, and an empty separator would remain where they were filtered out.
fn realizable_rows(entries: &[MenuEntry]) -> Vec<TrayRow> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item {
                id, label, enabled, ..
            } if REALIZABLE_ACTIONS.contains(&id.as_str()) => Some(TrayRow {
                id: id.clone(),
                label: label.clone(),
                enabled: *enabled,
            }),
            _ => None,
        })
        .collect()
}

/// Builds the native menu from the rows the client can realize.
fn build_menu(rows: &[TrayRow]) -> Result<Menu, String> {
    let menu = Menu::new();
    for row in rows {
        let item = MenuItem::with_id(row.id.as_str(), row.label.as_str(), row.enabled, None);
        menu.append(&item)
            .map_err(|error| format!("Failed to add a tray menu entry: {error}"))?;
    }
    Ok(menu)
}

/// Decodes the embedded icon into the RGBA form tray-icon accepts.
#[cfg(not(target_os = "linux"))]
fn icon() -> Result<tray_icon::Icon, String> {
    let image = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
        .map_err(|error| format!("Failed to decode the tray icon: {error}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    tray_icon::Icon::from_rgba(image.into_raw(), width, height)
        .map_err(|error| format!("Failed to build the tray icon: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::Poll;
    use tray_icon::menu::MenuId;

    fn actions() -> UnboundedSender<String> {
        mpsc::unbounded_channel().0
    }

    /// Resolves a future that is already ready without starting a runtime.
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        let mut future = std::pin::pin!(future);
        let waker = std::task::Waker::noop();
        let mut context = std::task::Context::from_waker(waker);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn click(button: MouseButton, button_state: MouseButtonState) -> TrayIconEvent {
        TrayIconEvent::Click {
            id: tray_icon::TrayIconId::new("test"),
            position: tray_icon::dpi::PhysicalPosition::new(0.0, 0.0),
            rect: tray_icon::Rect::default(),
            button,
            button_state,
        }
    }

    #[test]
    fn the_handle_can_be_cloned_into_other_threads() {
        fn assert_traits<T: Clone + Send + Sync>() {}
        assert_traits::<TrayHandle>();
    }

    #[test]
    fn the_handle_only_queues_what_the_host_applies() {
        let (handle, mut host) = channel(actions());
        handle
            .present(TrayModel {
                entries: Vec::new(),
            })
            .expect("the host is running");
        handle
            .set_tooltip("tTerm".to_string())
            .expect("the host is running");
        assert!(
            !handle.is_present(),
            "a queued present is not an applied one"
        );
        assert!(matches!(
            host.commands.try_recv(),
            Ok(HostCommand::Present(model)) if model.entries.is_empty()
        ));
        assert!(matches!(
            host.commands.try_recv(),
            Ok(HostCommand::SetTooltip(text)) if text == "tTerm"
        ));
        assert!(host.commands.try_recv().is_err());
    }

    #[test]
    fn a_queued_removal_clears_presence_before_the_host_applies_it() {
        let (handle, mut host) = channel(actions());
        // The state a successful `Present` apply leaves behind. Applying one
        // here would create an `NSStatusItem`, which needs the running event
        // loop a unit test does not have.
        host.shared.present.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        assert!(
            !handle.is_present(),
            "Linux cannot prove a StatusNotifier watcher exists"
        );
        #[cfg(not(target_os = "linux"))]
        assert!(handle.is_present());
        handle.remove().expect("the host is running");
        assert!(!handle.is_present());
        assert!(matches!(host.commands.try_recv(), Ok(HostCommand::Remove)));
    }

    #[test]
    fn a_present_after_a_removal_is_queued_again() {
        let (handle, mut host) = channel(actions());
        host.shared.present.store(true, Ordering::SeqCst);
        handle.remove().expect("the host is running");
        handle
            .present(TrayModel {
                entries: Vec::new(),
            })
            .expect("the host is running");
        assert!(
            !handle.is_present(),
            "the removal is still waiting to be applied"
        );
        assert!(matches!(host.commands.try_recv(), Ok(HostCommand::Remove)));
        assert!(matches!(
            host.commands.try_recv(),
            Ok(HostCommand::Present(_))
        ));
    }

    #[test]
    fn a_closed_host_makes_every_delivery_fail() {
        let (handle, host) = channel(actions());
        drop(host);
        assert!(
            handle
                .present(TrayModel {
                    entries: Vec::new()
                })
                .is_err()
        );
        assert!(handle.set_tooltip("tTerm".to_string()).is_err());
        assert!(handle.dispatch(Box::new(|| {})).is_err());
        assert!(handle.remove().is_err());
        assert!(!handle.is_present());
    }

    #[test]
    fn take_error_reports_the_last_failure_once() {
        let (handle, host) = channel(actions());
        assert_eq!(handle.take_error(), None);
        host.shared.record_error("the first failure".to_string());
        host.shared.record_error("the last failure".to_string());
        assert_eq!(handle.take_error().as_deref(), Some("the last failure"));
        assert_eq!(handle.take_error(), None);
    }

    #[test]
    fn dispatch_runs_its_closure_when_the_host_applies_it() {
        let (handle, mut host) = channel(actions());
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        handle
            .dispatch(Box::new(move || flag.store(true, Ordering::SeqCst)))
            .expect("the host is running");
        assert!(!ran.load(Ordering::SeqCst));
        let command = block_on(host.recv()).expect("a queued command");
        host.apply(command);
        assert!(ran.load(Ordering::SeqCst));
    }

    #[test]
    fn a_tooltip_waits_for_the_next_icon() {
        let (handle, mut host) = channel(actions());
        handle
            .set_tooltip("tTerm".to_string())
            .expect("the host is running");
        let command = block_on(host.recv()).expect("a queued command");
        host.apply(command);
        assert_eq!(host.tooltip.as_deref(), Some("tTerm"));
    }

    #[test]
    fn a_left_release_asks_for_the_window_and_other_clicks_do_not() {
        assert_eq!(
            tray_action(&click(MouseButton::Left, MouseButtonState::Up)).as_deref(),
            Some("tray-show")
        );
        assert_eq!(
            tray_action(&click(MouseButton::Left, MouseButtonState::Down)),
            None
        );
        assert_eq!(
            tray_action(&click(MouseButton::Right, MouseButtonState::Up)),
            None
        );
        assert_eq!(
            tray_action(&click(MouseButton::Middle, MouseButtonState::Up)),
            None
        );
    }

    #[test]
    fn a_menu_event_forwards_the_id_the_client_gave_the_entry() {
        let event = MenuEvent {
            id: MenuId::new("tray-tunnel:t1"),
        };
        assert_eq!(menu_action(&event), "tray-tunnel:t1");
    }

    fn item(id: &str, label: &str) -> MenuEntry {
        MenuEntry::Item {
            id: id.to_string(),
            label: label.to_string(),
            enabled: true,
            checked: None,
        }
    }

    fn tray_model() -> Vec<MenuEntry> {
        vec![
            item("tray-show", "Show tTerm"),
            MenuEntry::Separator,
            MenuEntry::Submenu {
                label: "Port Forwarding".to_string(),
                entries: vec![
                    item("tray-tunnel:t1", "Tunnel"),
                    MenuEntry::Separator,
                    item("tray-tunnels-page", "Open Port Forwarding"),
                ],
            },
            MenuEntry::Separator,
            item("tray-updates", "Check for updates…"),
            item("tray-quit", "Quit"),
        ]
    }

    #[test]
    fn the_menu_keeps_only_the_two_realizable_top_level_rows_in_model_order() {
        assert_eq!(
            realizable_rows(&tray_model()),
            vec![
                TrayRow {
                    id: "tray-show".to_string(),
                    label: "Show tTerm".to_string(),
                    enabled: true,
                },
                TrayRow {
                    id: "tray-quit".to_string(),
                    label: "Quit".to_string(),
                    enabled: true,
                },
            ]
        );
    }

    #[test]
    fn the_filter_drops_separators_submenus_updates_and_tunnel_rows() {
        let entries = vec![
            MenuEntry::Separator,
            MenuEntry::Submenu {
                label: "Port Forwarding".to_string(),
                entries: vec![item("tray-show", "Nested show")],
            },
            item("tray-updates", "Check for updates"),
            item("tray-tunnel:t1", "Tunnel"),
            MenuEntry::Item {
                id: String::new(),
                label: "No tunnels".to_string(),
                enabled: false,
                checked: None,
            },
        ];
        assert!(realizable_rows(&entries).is_empty());
    }

    #[test]
    fn the_filter_preserves_the_model_order_of_the_realizable_rows() {
        let entries = vec![
            item("tray-quit", "Quit"),
            MenuEntry::Separator,
            item("tray-show", "Show tTerm"),
        ];
        assert_eq!(
            realizable_rows(&entries)
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tray-quit", "tray-show"]
        );
    }

    #[test]
    fn the_handle_injects_directly_as_the_platform_tray() {
        let (handle, mut host) = channel(actions());
        let tray: Arc<dyn Tray> = Arc::new(handle);
        tray.present(TrayModel {
            entries: vec![item("tray-show", "Show tTerm")],
        })
        .expect("the host is running");
        tray.set_tooltip("tTerm".to_string())
            .expect("the host is running");
        assert!(!tray.is_present(), "a queued present is not an applied one");
        assert!(matches!(
            host.commands.try_recv(),
            Ok(HostCommand::Present(model)) if model.entries.len() == 1
        ));
        assert!(matches!(
            host.commands.try_recv(),
            Ok(HostCommand::SetTooltip(text)) if text == "tTerm"
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_applies_present_without_creating_an_icon_or_reporting_presence() {
        let (handle, mut host) = channel(actions());
        handle
            .present(TrayModel {
                entries: vec![item("tray-show", "Show tTerm")],
            })
            .expect("the host is running");
        let command = block_on(host.recv()).expect("a queued command");
        host.apply(command);
        assert!(host.icon.is_none());
        assert!(!handle.is_present());
        host.shared.present.store(true, Ordering::SeqCst);
        assert!(!handle.is_present());
    }
}
