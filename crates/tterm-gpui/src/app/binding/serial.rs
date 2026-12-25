//! The serial state a tab keeps while its port is open, and across a reopen.
//!
//! A serial tab's HEX, timestamp and local-echo choices belong to the tab,
//! not to one connection attempt: the control bar changes them while the port
//! runs, and a reconnect must open the port the way the bar last set it. The
//! same display state is shared with the live session, so output and input
//! read the choices without asking the window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::serial::SerialOptions;
use tterm_core::serial::echo::SentEcho;
use tterm_core::serial::settings::default_serial_options;

use super::TabBinding;

/// How a serial tab currently shows its session.
///
/// The window's control bar changes these flags while the port runs; the
/// session reads them for every output chunk and typed key. They are atomic
/// because the parser thread and the window both read them.
#[derive(Debug, Default)]
pub struct SerialDisplayState {
    hex_view: AtomicBool,
    timestamps: AtomicBool,
    local_echo: AtomicBool,
}

impl SerialDisplayState {
    /// The display a serial connection starts with.
    fn from_connection(connection: &PtyConnectionOptions) -> Self {
        match connection.serial.as_ref() {
            Some(options) => Self::from_options(options),
            None => Self::default(),
        }
    }

    /// The display the saved settings describe.
    pub(crate) fn from_options(options: &SerialOptions) -> Self {
        Self {
            hex_view: AtomicBool::new(options.hex_view),
            timestamps: AtomicBool::new(options.timestamps),
            local_echo: AtomicBool::new(options.local_echo),
        }
    }

    /// Whether received bytes show as hex.
    pub fn hex_view(&self) -> bool {
        self.hex_view.load(Ordering::Acquire)
    }

    /// Shows received bytes as hex, or as text again.
    pub fn set_hex_view(&self, hex: bool) {
        self.hex_view.store(hex, Ordering::Release);
    }

    /// Whether each output line starts with its arrival time.
    pub fn timestamps(&self) -> bool {
        self.timestamps.load(Ordering::Acquire)
    }

    /// Stamps each output line with its arrival time, or stops doing so.
    pub fn set_timestamps(&self, enabled: bool) {
        self.timestamps.store(enabled, Ordering::Release);
    }

    /// Whether typed text is echoed into the display.
    pub fn local_echo(&self) -> bool {
        self.local_echo.load(Ordering::Acquire)
    }

    /// Echoes typed text into the display, for devices that do not echo it.
    pub fn set_local_echo(&self, enabled: bool) {
        self.local_echo.store(enabled, Ordering::Release);
    }
}

/// A serial tab's connection and the display its session shares.
#[derive(Default)]
pub(crate) struct SerialBinding {
    connection: Mutex<Option<PtyConnectionOptions>>,
    display: Mutex<Option<Arc<SerialDisplayState>>>,
}

impl SerialBinding {
    /// Records a serial connection, keeping the display a previous generation
    /// of this binding created so the bar's toggles survive a reconnect.
    fn store(&self, connection: &PtyConnectionOptions) {
        *self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(connection.clone());
        let mut display = self.display.lock().unwrap_or_else(PoisonError::into_inner);
        if display.is_none() {
            *display = Some(Arc::new(SerialDisplayState::from_connection(connection)));
        }
    }

    /// Forgets a serial connection and its display, as a reused tab needs.
    fn clear(&self) {
        *self
            .connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self.display.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn connection(&self) -> Option<PtyConnectionOptions> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn display(&self) -> Option<Arc<SerialDisplayState>> {
        self.display
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn is_connected(&self) -> bool {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

impl TabBinding {
    /// Records whether this tab opens a serial port, keeping the options and
    /// the display its session shares.
    ///
    /// A tab reused for a local or SSH session clears both, so a serial
    /// reconnect can never reopen a port the tab no longer owns.
    pub(crate) fn set_serial_connection(&self, connection: &PtyConnectionOptions) {
        if connection.connection_type.as_deref() == Some("serial") {
            self.serial.store(connection);
        } else {
            self.serial.clear();
        }
    }

    /// Whether this tab runs a serial session.
    pub fn is_serial(&self) -> bool {
        self.serial.is_connected()
    }

    /// The connection a serial reconnect opens.
    ///
    /// The current display flags replace the saved ones, so reconnecting
    /// reopens the port with the HEX choice the control bar last made.
    pub fn serial_connection(&self) -> Option<PtyConnectionOptions> {
        let mut connection = self.serial.connection()?;
        if let Some(display) = self.serial.display() {
            let serial = connection.serial.get_or_insert_with(default_serial_options);
            serial.hex_view = display.hex_view();
            serial.timestamps = display.timestamps();
            serial.local_echo = display.local_echo();
        }
        Some(connection)
    }

    /// The display the live session shares with the control bar.
    pub fn serial_display(&self) -> Option<Arc<SerialDisplayState>> {
        self.serial.display()
    }

    /// Whether received bytes show as hex.
    pub fn serial_hex_view(&self) -> bool {
        self.serial
            .display()
            .is_some_and(|display| display.hex_view())
    }

    /// Shows received bytes as hex, or as text again.
    pub fn set_serial_hex_view(&self, hex: bool) {
        if let Some(display) = self.serial.display() {
            display.set_hex_view(hex);
        }
    }

    /// Whether each output line starts with its arrival time.
    pub fn serial_timestamps(&self) -> bool {
        self.serial
            .display()
            .is_some_and(|display| display.timestamps())
    }

    /// Stamps each output line with its arrival time, or stops doing so.
    pub fn set_serial_timestamps(&self, enabled: bool) {
        if let Some(display) = self.serial.display() {
            display.set_timestamps(enabled);
        }
    }

    /// Whether typed text is echoed into the display.
    pub fn serial_local_echo(&self) -> bool {
        self.serial
            .display()
            .is_some_and(|display| display.local_echo())
    }

    /// Echoes typed text into the display, for devices that do not echo it.
    pub fn set_serial_local_echo(&self, enabled: bool) {
        if let Some(display) = self.serial.display() {
            display.set_local_echo(enabled);
        }
    }

    /// Shows what the send bar sent in this tab's display, when its session
    /// is still live.
    pub fn echo_serial_send(&self, sent: SentEcho<'_>) -> bool {
        self.session()
            .is_some_and(|session| session.echo_serial_send(sent))
    }

    /// Marks a tab as a serial session without opening a port, so window
    /// tests never reach a device.
    #[cfg(test)]
    pub(crate) fn set_test_serial_connection(&self, connection: &PtyConnectionOptions) {
        self.set_serial_connection(connection);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use tterm_core::core::session::types::PtyConnectionOptions;
    use tterm_core::serial::SerialOptions;
    use tterm_core::serial::settings::default_serial_options;
    use tterm_core::workspace::tab_attention::TabAttentionStore;

    use super::super::TabBinding;

    fn binding() -> TabBinding {
        TabBinding::new(
            "tab-serial".to_string(),
            Rc::new(RefCell::new(TabAttentionStore::new())),
        )
    }

    fn serial_connection(port: &str, hex_view: bool) -> PtyConnectionOptions {
        let serial = SerialOptions {
            port: port.to_string(),
            hex_view,
            timestamps: false,
            local_echo: false,
            ..default_serial_options()
        };
        PtyConnectionOptions {
            connection_type: Some("serial".to_string()),
            profile_id: Some("console".to_string()),
            profile_name: Some("Console".to_string()),
            serial: Some(serial),
            ..PtyConnectionOptions::default()
        }
    }

    fn local_connection() -> PtyConnectionOptions {
        PtyConnectionOptions {
            connection_type: Some("terminal".to_string()),
            terminal_shell: Some("auto".to_string()),
            ..PtyConnectionOptions::default()
        }
    }

    #[test]
    fn a_serial_tab_reports_its_connection_and_display() {
        let binding = binding();
        assert!(!binding.is_serial());
        assert!(binding.serial_connection().is_none());
        assert!(binding.serial_display().is_none());

        binding.set_serial_connection(&serial_connection("/dev/ttyUSB0", true));
        assert!(binding.is_serial());
        assert!(binding.serial_hex_view());
        assert!(!binding.serial_timestamps());
        assert!(!binding.serial_local_echo());
        assert!(binding.serial_display().is_some());
        assert_eq!(
            binding
                .serial_connection()
                .and_then(|connection| connection.serial)
                .map(|serial| serial.port),
            Some("/dev/ttyUSB0".to_string())
        );
    }

    #[test]
    fn the_display_starts_from_the_first_connection() {
        let binding = binding();
        let mut connection = serial_connection("/dev/ttyUSB0", false);
        let serial = connection.serial.as_mut().expect("serial settings");
        serial.timestamps = true;
        serial.local_echo = true;

        binding.set_serial_connection(&connection);

        assert!(binding.serial_timestamps());
        assert!(binding.serial_local_echo());
        assert!(!binding.serial_hex_view());
    }

    #[test]
    fn the_bars_toggles_survive_a_reconnect() {
        let binding = binding();
        binding.set_serial_connection(&serial_connection("/dev/ttyUSB0", false));
        binding.set_serial_hex_view(true);
        binding.set_serial_timestamps(true);
        binding.set_serial_local_echo(true);

        // A reconnect stores the connection again, with the saved settings
        // still saying no to every display choice.
        binding.set_serial_connection(&serial_connection("/dev/ttyUSB1", false));

        assert!(binding.serial_hex_view());
        assert!(binding.serial_timestamps());
        assert!(binding.serial_local_echo());
        let connection = binding.serial_connection().expect("the serial connection");
        let serial = connection.serial.expect("the serial settings");
        assert_eq!(serial.port, "/dev/ttyUSB1");
        assert!(
            serial.hex_view,
            "a reconnect reopens with the current HEX choice"
        );
        assert!(serial.timestamps);
        assert!(serial.local_echo);
    }

    #[test]
    fn a_reused_tab_drops_its_serial_state() {
        let binding = binding();
        binding.set_serial_connection(&serial_connection("/dev/ttyUSB0", true));
        assert!(binding.is_serial());

        binding.set_serial_connection(&local_connection());

        assert!(!binding.is_serial());
        assert!(binding.serial_connection().is_none());
        assert!(binding.serial_display().is_none());
        assert!(!binding.serial_hex_view());
    }
}
