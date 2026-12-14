//! The connection a restored serial tab reopens.
//!
//! A saved serial tab carries two things: the id of the saved connection it
//! came from, and a copy of its port settings for the case where that saved
//! connection is gone. The saved connection wins, because it may have been
//! edited since the workspace was written; the copy is the fallback that keeps
//! the tab usable after a deletion. A tab with neither detail has no port to
//! open and stays an inert placeholder.

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::profiles::connection::connection_options_for_profile;
use tterm_core::profiles::types::SavedProfile;
use tterm_core::serial::SerialOptions;
use tterm_core::serial::settings::{default_serial_options, normalize_serial_settings};
use tterm_core::workspace::tab::TabConnection;

/// Reads a saved serial profile by id.
pub(crate) type ProfileLookup<'a> = dyn Fn(&str) -> Result<Option<SavedProfile>, String> + 'a;

/// The serial fields a restored tab saved for itself.
pub(crate) struct SerialTabSettings {
    profile_id: Option<String>,
    profile_name: Option<String>,
    encoding: Option<String>,
    session_log: Option<String>,
    serial: SerialOptions,
}

impl SerialTabSettings {
    /// Reads the fields a serial connection stores in the workspace.
    pub(crate) fn from_connection(connection: &TabConnection) -> Self {
        let serial = connection
            .saved_field("serial")
            .map(normalize_serial_settings)
            .unwrap_or_else(default_serial_options);
        Self {
            profile_id: saved_text(connection, "profileId"),
            profile_name: saved_text(connection, "profileName"),
            encoding: saved_text(connection, "encoding"),
            session_log: saved_text(connection, "sessionLog"),
            serial,
        }
    }

    /// The connection the tab saved inline, when it names a port.
    fn inline_options(&self) -> Result<PtyConnectionOptions, String> {
        let serial = self
            .serial
            .clone()
            .validated()
            .map_err(|_| no_port_reason())?;
        Ok(PtyConnectionOptions {
            connection_type: Some("serial".to_string()),
            profile_id: self.profile_id.clone(),
            profile_name: self.profile_name.clone(),
            encoding: self.encoding.clone(),
            session_log: self.session_log.clone(),
            serial: Some(serial),
            ..PtyConnectionOptions::default()
        })
    }
}

/// The connection a restored serial tab opens, or why it cannot reopen.
///
/// `find` resolves the saved connection, so a test can answer without the
/// application database.
pub(crate) fn serial_launch_options(
    settings: &SerialTabSettings,
    find: &ProfileLookup<'_>,
) -> Result<PtyConnectionOptions, String> {
    if let Some(profile_id) = settings.profile_id.as_deref() {
        match find(profile_id)? {
            Some(profile) if profile.connection_type == "serial" => {
                return connection_options_for_profile(&profile);
            }
            Some(profile) => {
                return Err(format!(
                    "'{}' is not a serial connection, so the saved serial tab was not opened.",
                    profile.name
                ));
            }
            // The saved connection was deleted; the tab's own copy is all
            // that is left, and it is used only when it names a port.
            None => {
                return settings
                    .inline_options()
                    .map_err(|_| missing_profile_reason());
            }
        }
    }
    settings.inline_options()
}

fn saved_text(connection: &TabConnection, key: &str) -> Option<String> {
    connection
        .saved_field(key)
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn no_port_reason() -> String {
    "The saved serial tab has no port to reopen. Open it from its saved connection.".to_string()
}

fn missing_profile_reason() -> String {
    "The saved serial connection no longer exists, and the tab saved no port to reopen. Open it \
     from its saved connection."
        .to_string()
}

#[cfg(test)]
mod tests {
    use tterm_core::profiles::types::SavedProfile;

    use super::{SerialTabSettings, serial_launch_options};
    use tterm_core::workspace::tab::TabConnection;

    fn connection(serial: serde_json::Value) -> TabConnection {
        serde_json::from_value(serde_json::json!({
            "type": "serial",
            "profileId": "console",
            "profileName": "Console",
            "encoding": "utf-8",
            "sessionLog": "never",
            "serial": serial,
        }))
        .expect("serial connection")
    }

    fn serial_profile(port: &str) -> SavedProfile {
        serde_json::from_value(serde_json::json!({
            "id": "console",
            "name": "Console",
            "connection_type": "serial",
            "serial": { "port": port, "baudRate": 9600 },
        }))
        .expect("saved serial profile")
    }

    #[test]
    fn the_saved_connection_wins_over_the_tabs_own_copy() {
        let settings = SerialTabSettings::from_connection(&connection(
            serde_json::json!({ "port": "/dev/ttyOLD" }),
        ));
        let options = serial_launch_options(&settings, &|_| Ok(Some(serial_profile("COM7"))))
            .expect("the saved profile opens");

        assert_eq!(options.connection_type.as_deref(), Some("serial"));
        assert_eq!(options.profile_id.as_deref(), Some("console"));
        let serial = options.serial.expect("serial settings");
        assert_eq!(serial.port, "COM7");
        assert_eq!(serial.baud_rate, 9600);
    }

    #[test]
    fn a_deleted_connection_falls_back_to_the_tabs_own_port() {
        let settings = SerialTabSettings::from_connection(&connection(
            serde_json::json!({ "port": " /dev/ttyOLD " }),
        ));
        let options =
            serial_launch_options(&settings, &|_| Ok(None)).expect("the tab's own port opens");

        assert_eq!(options.profile_id.as_deref(), Some("console"));
        assert_eq!(options.profile_name.as_deref(), Some("Console"));
        assert_eq!(options.encoding.as_deref(), Some("utf-8"));
        assert_eq!(options.session_log.as_deref(), Some("never"));
        let serial = options.serial.expect("serial settings");
        assert_eq!(serial.port, "/dev/ttyOLD");
    }

    #[test]
    fn a_deleted_connection_without_a_port_is_an_error() {
        let settings =
            SerialTabSettings::from_connection(&connection(serde_json::json!({ "port": "  " })));
        let error = serial_launch_options(&settings, &|_| Ok(None))
            .expect_err("there is no port to reopen");

        assert!(error.contains("no port to reopen"), "{error}");
    }

    #[test]
    fn a_saved_connection_of_another_kind_is_rejected() {
        let settings = SerialTabSettings::from_connection(&connection(
            serde_json::json!({ "port": "/dev/ttyUSB0" }),
        ));
        let ssh: SavedProfile = serde_json::from_value(serde_json::json!({
            "id": "console",
            "name": "Production",
            "connection_type": "ssh",
            "host": "example.com",
            "username": "user",
        }))
        .expect("saved ssh profile");
        let error = serial_launch_options(&settings, &|_| Ok(Some(ssh.clone())))
            .expect_err("an SSH connection is not a serial port");

        assert!(error.contains("not a serial connection"), "{error}");
    }
}
