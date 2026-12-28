//! Whether the user asked the operating system to reduce motion.
//!
//! macOS and Windows expose the setting as a plain call, and Linux desktops
//! publish it through the XDG settings portal. None of them offers one change
//! notification that works from a worker thread on all three, so [`watch`]
//! reads it again every few seconds on a thread of its own.

use std::time::Duration;

/// Starts a thread that reads the system setting every `interval` and passes
/// each reading that differs from the last to `report`, beginning with the
/// first. The thread stops once `report` returns `false`, which it does when
/// nobody is listening any more.
pub fn watch(
    interval: Duration,
    report: impl FnMut(Result<bool, String>) -> bool + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("reduced-motion".to_string())
        .spawn(move || {
            let mut reader = Reader::new();
            follow(|| reader.read(), || std::thread::sleep(interval), report);
        })
        .map(|_| ())
        .map_err(|error| format!("Failed to start following the reduce motion setting: {error}"))
}

/// Reports every reading that differs from the one before, waiting between
/// readings, until `report` declines.
fn follow(
    mut read: impl FnMut() -> Result<bool, String>,
    mut wait: impl FnMut(),
    mut report: impl FnMut(Result<bool, String>) -> bool,
) {
    let mut last = None;
    loop {
        let reading = read();
        if last.as_ref() != Some(&reading) {
            if !report(reading.clone()) {
                return;
            }
            last = Some(reading);
        }
        wait();
    }
}

#[cfg(target_os = "macos")]
struct Reader;

#[cfg(target_os = "macos")]
impl Reader {
    fn new() -> Self {
        Self
    }

    /// The Accessibility > Display > Reduce motion switch.
    fn read(&mut self) -> Result<bool, String> {
        use objc2_app_kit::NSWorkspace;

        Ok(objc2::rc::autoreleasepool(|_| {
            NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
        }))
    }
}

#[cfg(windows)]
struct Reader;

#[cfg(windows)]
impl Reader {
    fn new() -> Self {
        Self
    }

    /// The inverse of Settings > Accessibility > Visual effects > Animation
    /// effects.
    fn read(&mut self) -> Result<bool, String> {
        use windows::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
        };
        use windows::core::BOOL;

        let mut animated = BOOL::from(true);
        // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL through the
        // pointer, which points at a live local of that type.
        unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut animated).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .map_err(|error| format!("Failed to read whether Windows shows animations: {error}"))?;
        Ok(!animated.as_bool())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
use portal::Reader;

#[cfg(all(unix, not(target_os = "macos")))]
mod portal {
    use zbus::{Connection, OwnedVariant, Proxy, Variant};

    const PORTAL: &str = "org.freedesktop.portal.Desktop";
    const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
    const SETTINGS: &str = "org.freedesktop.portal.Settings";

    /// Reads the setting through the XDG settings portal, keeping one session
    /// bus connection across readings.
    pub(super) struct Reader {
        connection: Option<Connection>,
    }

    impl Reader {
        pub(super) fn new() -> Self {
            Self { connection: None }
        }

        /// The portal's own reduced-motion preference where it has one, and
        /// otherwise GNOME's or KDE's animation setting. A desktop that
        /// publishes none of them has no preference.
        pub(super) fn read(&mut self) -> Result<bool, String> {
            let reading = zbus::block_on(self.ask());
            if reading.is_err() {
                // The bus may have restarted, so the next reading connects
                // again instead of reusing a dead connection.
                self.connection = None;
            }
            reading
        }

        async fn ask(&mut self) -> Result<bool, String> {
            let connection = match &self.connection {
                Some(connection) => connection.clone(),
                None => {
                    let connection = Connection::session().await.map_err(|error| {
                        format!("Failed to reach the session bus for the motion setting: {error}")
                    })?;
                    self.connection = Some(connection.clone());
                    connection
                }
            };
            let settings = Proxy::new(&connection, PORTAL, PORTAL_PATH, SETTINGS)
                .await
                .map_err(|error| format!("Failed to reach the desktop settings portal: {error}"))?;
            if let Some(preference) =
                setting::<u32>(&settings, "org.freedesktop.appearance", "reduced-motion").await
            {
                return Ok(preference == 1);
            }
            if let Some(animated) = setting::<bool>(
                &settings,
                "org.gnome.desktop.interface",
                "enable-animations",
            )
            .await
            {
                return Ok(!animated);
            }
            Ok(kde_animation_factor(&settings)
                .await
                .is_some_and(|factor| factor <= 0.0))
        }
    }

    /// One portal setting, or `None` when the desktop does not publish it.
    async fn setting<T>(settings: &Proxy<'_>, namespace: &str, key: &str) -> Option<T>
    where
        T: TryFrom<Variant<'static>>,
        <T as TryFrom<Variant<'static>>>::Error: Into<zbus::Error>,
    {
        // `Read` wraps the value in a second variant, which `downcast` unwraps;
        // every portal version still has it, unlike the newer `ReadOne`.
        let value: OwnedVariant = settings.call("Read", &(namespace, key)).await.ok()?;
        Variant::from(value).downcast::<T>().ok()
    }

    /// How fast KDE plays its animations, where 0 turns them off. KDE stores
    /// it as text in kdeglobals, so it may arrive as a string.
    async fn kde_animation_factor(settings: &Proxy<'_>) -> Option<f64> {
        const GROUP: &str = "org.kde.kdeglobals.KDE";
        const KEY: &str = "AnimationDurationFactor";
        if let Some(factor) = setting::<f64>(settings, GROUP, KEY).await {
            return Some(factor);
        }
        setting::<String>(settings, GROUP, KEY)
            .await
            .and_then(|text| text.trim().parse().ok())
    }
}

#[cfg(not(any(unix, windows)))]
struct Reader;

#[cfg(not(any(unix, windows)))]
impl Reader {
    fn new() -> Self {
        Self
    }

    fn read(&mut self) -> Result<bool, String> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::follow;

    #[test]
    fn only_changes_are_reported_starting_with_the_first_reading() {
        let mut readings =
            VecDeque::from(vec![Ok(false), Ok(false), Ok(true), Ok(true), Ok(false)]);
        let mut reports = Vec::new();
        follow(
            || readings.pop_front().unwrap_or(Ok(false)),
            || {},
            |reading| {
                reports.push(reading);
                // Stop on the second change back to motion.
                reports.len() < 3
            },
        );
        assert_eq!(reports, vec![Ok(false), Ok(true), Ok(false)]);
        assert!(readings.is_empty());
    }

    #[test]
    fn a_failure_is_reported_once_and_a_recovery_again() {
        let mut readings = VecDeque::from(vec![
            Err("no bus".to_string()),
            Err("no bus".to_string()),
            Ok(true),
        ]);
        let mut reports = Vec::new();
        follow(
            || readings.pop_front().unwrap_or(Ok(true)),
            || {},
            |reading| {
                reports.push(reading);
                reports.len() < 2
            },
        );
        assert_eq!(reports, vec![Err("no bus".to_string()), Ok(true)]);
    }

    #[test]
    fn a_declined_report_stops_following_without_waiting() {
        let mut waits = 0;
        follow(|| Ok(true), || waits += 1, |_| false);
        assert_eq!(waits, 0);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn this_system_answers_with_its_plain_call() {
        let reading = super::Reader::new().read();
        assert!(reading.is_ok(), "{reading:?}");
    }
}
