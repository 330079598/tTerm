//! Whether the Linux desktop will actually draw a StatusNotifierItem tray icon.
//!
//! A tray icon on Linux is a D-Bus service that a panel picks up through the
//! StatusNotifierWatcher. Some desktops, such as GNOME without an
//! AppIndicator extension, run no watcher or no panel that hosts icons, and an
//! icon registered there is never shown. Hiding the window to such a tray
//! would leave no way back to it, so the client asks here first.

use zbus::fdo::DBusProxy;
use zbus::names::BusName;
use zbus::{Connection, Proxy};

/// The watcher's well-known name, object path and interface, as KDE defined
/// them and every StatusNotifier host implements them.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

/// Whether the session bus has a StatusNotifier watcher with at least one
/// host, that is a panel, registered to draw the icons it tracks.
pub async fn host_available() -> Result<bool, String> {
    let connection = Connection::session()
        .await
        .map_err(|error| format!("Failed to reach the session bus for the tray: {error}"))?;
    let bus = DBusProxy::new(&connection)
        .await
        .map_err(|error| format!("Failed to query the session bus for the tray: {error}"))?;
    let watcher_name = BusName::try_from(WATCHER)
        .map_err(|error| format!("The tray watcher name is invalid: {error}"))?;
    let watched = bus
        .name_has_owner(watcher_name)
        .await
        .map_err(|error| format!("Failed to look for the tray watcher: {error}"))?;
    if !watched {
        return Ok(false);
    }
    let watcher = Proxy::new(&connection, WATCHER, WATCHER_PATH, WATCHER)
        .await
        .map_err(|error| format!("Failed to reach the tray watcher: {error}"))?;
    watcher
        .get_property::<bool>("IsStatusNotifierHostRegistered")
        .await
        .map_err(|error| format!("Failed to ask the tray watcher for a panel: {error}"))
}

/// [`host_available`] for a thread with no async runtime of its own.
///
/// It blocks the calling thread for a D-Bus round trip or two, so call it from
/// a worker thread, never from the UI thread or an async task.
pub fn host_available_blocking() -> Result<bool, String> {
    zbus::block_on(host_available())
}
