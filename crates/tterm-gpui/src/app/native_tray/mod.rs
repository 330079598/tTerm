//! The native tray icon the GPUI client installs from its application thread.
//!
//! The platform rules where an icon may live decide the shape of this module.
//! macOS needs a running `NSApplication` on the main thread before an
//! `NSStatusItem` exists, and Windows needs a running message loop; creating
//! one earlier is what makes fullscreen apps misbehave. Linux registers a
//! StatusNotifierItem over D-Bus, which only shows where a panel hosts such
//! icons, so there the icon counts as present only once one does. No caller
//! therefore
//! touches the native icon directly. [`TrayHandle`] can be cloned into any
//! thread and only queues [`HostCommand`] values, while the [`TrayHost`] that
//! owns the icon stays on the application thread, where the caller drives it
//! with [`TrayHost::recv`] and [`TrayHost::apply`] once the event loop runs.
//!
//! Clicks and menu choices leave the process through the platform's own
//! channels. tray-icon and muda allow installing those handlers once per
//! process, so the handlers installed by [`channel`] read the newest actions
//! queue from a process-wide slot instead of capturing one.

mod animation;
mod icon;
mod menu;
mod presence;
mod raster;
#[cfg(test)]
mod tests;

use std::future::{Future, poll_fn};
use std::pin::pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::task::Poll;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tterm_core::workspace::tab_attention::AgentActivity;
use tterm_platform::tray::{Tray, TrayModel};

/// The action a left click sends; it is the id the client's tray policy
/// already handles as "bring the window back".
const SHOW_ACTION: &str = "tray-show";

/// The action the core uses to refresh the tooltip and tunnel menu when the
/// pointer enters the icon, before the menu opens.
pub(super) const HOVER_ACTION: &str = "tray-hover";

/// One change the application thread applies to the native tray icon.
pub enum HostCommand {
    /// Installs the icon with this menu, or replaces the menu of the icon that
    /// is already installed.
    Present(TrayModel),
    /// Removes the icon until the next [`HostCommand::Present`].
    Remove,
    /// Sets the tooltip on the installed icon and on every icon created later.
    SetTooltip(String),
    /// Switches between the base icon and the red-dot icon without recreating
    /// the installed tray.
    SetAttention(bool),
    /// Redraws the installed icon, because the colour of the taskbar behind it
    /// may have changed.
    RefreshIcon,
    /// Makes the crab type or wave for what the agents across every tab are
    /// doing, or rest when none is busy.
    SetAgentActivity(Option<AgentActivity>),
    /// Turns the crab's agent animation on or off, as the user's setting asks.
    SetAnimated(bool),
    /// Runs a closure on the application thread.
    Dispatch(Box<dyn FnOnce() + Send>),
}

/// What [`TrayHost::wait`] woke up for.
pub enum Wake {
    /// A command for [`TrayHost::apply`].
    Command(HostCommand),
    /// The animation's next frame is due; see [`TrayHost::advance`].
    Frame,
    /// Every handle is gone, so no command will arrive again.
    Closed,
}

/// What the handle can report without waiting for the application thread.
#[derive(Default)]
struct Shared {
    /// Whether the last applied `Present` put an icon where the user sees it
    /// and no removal is pending.
    presence: presence::Presence,
    /// Whether the icon should show the red attention dot.
    attention: AtomicBool,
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
            attention: false,
            animation: animation::TrayAnimation::new(Instant::now()),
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

    /// Shows or hides the red dot that marks unseen notifications.
    pub fn set_attention(&self, attention: bool) -> Result<(), String> {
        let was = self.shared.attention.swap(attention, Ordering::SeqCst);
        if was == attention {
            return Ok(());
        }
        if let Err(error) = self.send(HostCommand::SetAttention(attention)) {
            self.shared.attention.store(was, Ordering::SeqCst);
            return Err(error);
        }
        Ok(())
    }

    /// Queues a redraw of the installed icon, for a system appearance change
    /// that may have turned the taskbar from light to dark or back.
    pub fn refresh_icon(&self) -> Result<(), String> {
        self.send(HostCommand::RefreshIcon)
    }

    /// Queues what the agents across every tab are doing, which the crab
    /// types or waves for.
    pub fn set_agent_activity(&self, activity: Option<AgentActivity>) -> Result<(), String> {
        self.send(HostCommand::SetAgentActivity(activity))
    }

    /// Queues whether the crab may animate at all.
    pub fn set_animated(&self, animated: bool) -> Result<(), String> {
        self.send(HostCommand::SetAnimated(animated))
    }

    /// Whether the next applied icon shows the red attention dot.
    pub fn attention(&self) -> bool {
        self.shared.attention.load(Ordering::SeqCst)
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
        self.shared.presence.set(false);
        self.send(HostCommand::Remove)
    }

    fn is_present(&self) -> bool {
        self.shared.presence.is_present()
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
    /// Whether the installed icon shows the red attention dot.
    attention: bool,
    /// Which frame of the crab the icon shows.
    animation: animation::TrayAnimation,
}

impl TrayHost {
    /// Waits for the next command to apply.
    pub async fn recv(&mut self) -> Option<HostCommand> {
        self.commands.recv().await
    }

    /// Waits for the next command or, while the crab animates, for its next
    /// frame, whichever comes first. `timer` returns a future that completes
    /// after the delay it is given, on the executor that drives the host.
    pub async fn wait<F>(&mut self, timer: impl FnOnce(Duration) -> F) -> Wake
    where
        F: Future<Output = ()>,
    {
        let mut frame = self.frame_delay().map(|delay| Box::pin(timer(delay)));
        // Receiving is cancel safe, so a frame that wins the race loses no
        // command.
        let mut command = pin!(self.recv());
        poll_fn(|context| {
            if let Poll::Ready(command) = command.as_mut().poll(context) {
                return Poll::Ready(command.map_or(Wake::Closed, Wake::Command));
            }
            let frame_due = frame
                .as_mut()
                .is_some_and(|frame| frame.as_mut().poll(context).is_ready());
            if frame_due {
                Poll::Ready(Wake::Frame)
            } else {
                Poll::Pending
            }
        })
        .await
    }

    /// How long until the animation's next frame, or `None` while the crab is
    /// still or no icon is installed to show it.
    pub fn frame_delay(&self) -> Option<Duration> {
        self.icon.as_ref()?;
        self.animation.next_frame(Instant::now())
    }

    /// Draws the frame the animation is on now.
    pub fn advance(&self) {
        self.refresh_icon();
    }

    /// Applies one command on the calling thread, which must be the
    /// application thread, and records every failure it cannot return.
    pub fn apply(&mut self, command: HostCommand) {
        match command {
            HostCommand::Present(model) => self.present(model),
            HostCommand::Remove => self.remove(),
            HostCommand::SetTooltip(text) => self.set_tooltip(text),
            HostCommand::SetAttention(attention) => self.set_attention(attention),
            HostCommand::RefreshIcon => self.refresh_icon(),
            HostCommand::SetAgentActivity(activity) => self.set_agent_activity(activity),
            HostCommand::SetAnimated(animated) => self.set_animated(animated),
            HostCommand::Dispatch(task) => task(),
        }
    }

    fn set_agent_activity(&mut self, activity: Option<AgentActivity>) {
        if self.animation.set_activity(activity, Instant::now()) {
            self.refresh_icon();
        }
    }

    fn set_animated(&mut self, animated: bool) {
        if self.animation.set_enabled(animated, Instant::now()) {
            self.refresh_icon();
        }
    }

    /// The artwork for the frame the animation is on now.
    fn artwork(&self) -> Result<tray_icon::Icon, String> {
        icon::icon(&self.animation.still(Instant::now()), self.attention)
    }

    fn present(&mut self, model: TrayModel) {
        let menu = match menu::build_menu(&model.entries) {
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
        #[cfg(not(target_os = "linux"))]
        self.shared.presence.set(true);
        #[cfg(target_os = "linux")]
        self.confirm_panel();
    }

    /// Reports the icon as present once a panel is known to draw it.
    ///
    /// tray-icon's Linux backend registers the icon whether or not any panel
    /// hosts StatusNotifier icons, and GNOME without an AppIndicator extension
    /// has none. The check is a D-Bus round trip, so it runs on a worker
    /// thread and answers for the presence it started from.
    #[cfg(target_os = "linux")]
    fn confirm_panel(&self) {
        let shared = Arc::clone(&self.shared);
        let started = shared.presence.generation();
        let spawned = std::thread::Builder::new()
            .name("tray-panel-check".to_string())
            .spawn(
                move || match tterm_platform::native::status_notifier::host_available_blocking() {
                    Ok(shown) => shared.presence.confirm(started, shown),
                    Err(error) => {
                        shared.presence.confirm(started, false);
                        shared.record_error(error);
                    }
                },
            );
        if let Err(error) = spawned {
            self.shared
                .record_error(format!("Failed to look for a tray panel: {error}"));
        }
    }

    fn create(&self, menu: tray_icon::menu::Menu) -> Result<TrayIcon, String> {
        let artwork = self.artwork()?;
        // The menu bar tints a template to suit itself, light or dark.
        #[cfg(target_os = "macos")]
        let builder = TrayIconBuilder::new().with_icon_templated(artwork);
        #[cfg(not(target_os = "macos"))]
        let builder = TrayIconBuilder::new().with_icon(artwork);
        let mut builder = builder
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
        self.shared.presence.set(false);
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

    fn set_attention(&mut self, attention: bool) {
        self.attention = attention;
        self.shared.attention.store(attention, Ordering::SeqCst);
        self.refresh_icon();
    }

    /// Draws the installed icon again from the current frame, ink and
    /// attention state, keeping the tray and its place.
    fn refresh_icon(&self) {
        let Some(icon) = self.icon.as_ref() else {
            return;
        };
        let shown = self.artwork().and_then(|artwork| {
            // A plain `set_icon` would drop the template flag on macOS.
            #[cfg(target_os = "macos")]
            let shown = icon.set_icon_templated(Some(artwork));
            #[cfg(not(target_os = "macos"))]
            let shown = icon.set_icon(Some(artwork));
            shown.map_err(|error| format!("Failed to update the tray icon: {error}"))
        });
        if let Err(error) = shown {
            self.shared.record_error(error);
        }
    }
}

impl Drop for TrayHost {
    fn drop(&mut self) {
        // The icon lives exactly as long as the host that created it, so the
        // drop removes it from the system tray.
        self.icon = None;
        self.shared.presence.set(false);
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
        MenuEvent::set_event_handler(Some(Arc::new(|event| forward(menu_action(&event)))));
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
        // A double click is the older way to ask for the window, and some
        // desktop environments still send it instead of a click.
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => Some(SHOW_ACTION.to_string()),
        // Hovering comes before the tooltip and the menu; bring both up to
        // date, including tunnels changed by a sync or an import.
        TrayIconEvent::Enter { .. } => Some(HOVER_ACTION.to_string()),
        _ => None,
    }
}

/// The action one menu event sends: the id the client gave the entry.
fn menu_action(event: &MenuEvent) -> String {
    event.id().0.clone()
}
