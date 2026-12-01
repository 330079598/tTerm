//! Pure rules for the WebDAV server and backup options form.
//!
//! The view reads the editable fields into a [`WebDavDraft`], so the rules
//! that decide what the user sees and what is sent to the core service can be
//! tested without a window.

use tterm_core::backup::remote::WebDavBackupSettings;
use tterm_core::backup::webdav::{parse_server_url, split_remote_directory};

/// Why the draft cannot be saved. The caller turns this into localized text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WebDavFormError {
    RetentionInvalid,
    PasswordMismatch,
}

/// The editable text of the WebDAV card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WebDavDraft {
    pub(crate) url: String,
    pub(crate) username: String,
    pub(crate) remote_directory: String,
    pub(crate) retention: String,
    pub(crate) password: String,
    pub(crate) backup_password: String,
    pub(crate) confirmation: String,
}

impl WebDavDraft {
    /// Builds the settings sent to the core service.
    ///
    /// An empty password keeps the saved one, which the core service resolves.
    fn settings(
        &self,
        base: &WebDavBackupSettings,
    ) -> Result<(WebDavBackupSettings, Option<String>), WebDavFormError> {
        let mut settings = base.clone();
        settings.url = self.url.trim().to_string();
        settings.username = self.username.trim().to_string();
        settings.remote_directory = self.remote_directory.trim().to_string();
        settings.retention_count = self
            .retention
            .trim()
            .parse::<u16>()
            .map_err(|_| WebDavFormError::RetentionInvalid)?;
        if !(1..=50).contains(&settings.retention_count) {
            return Err(WebDavFormError::RetentionInvalid);
        }
        let password = (!self.password.is_empty()).then(|| self.password.clone());
        Ok((settings, password))
    }

    /// The settings and passwords saved with the card.
    pub(crate) fn save(
        &self,
        base: &WebDavBackupSettings,
    ) -> Result<(WebDavBackupSettings, Option<String>, Option<String>), WebDavFormError> {
        if self.backup_password != self.confirmation {
            return Err(WebDavFormError::PasswordMismatch);
        }
        let (settings, password) = self.settings(base)?;
        let backup_password =
            (!self.backup_password.is_empty()).then(|| self.backup_password.clone());
        Ok((settings, password, backup_password))
    }

    /// The connection test uses the server fields only.
    ///
    /// A confirmation that has not been filled in yet must not disable a test
    /// connection: the encryption password is only checked when saving.
    pub(crate) fn test_connection(
        &self,
        base: &WebDavBackupSettings,
    ) -> Result<(WebDavBackupSettings, Option<String>), WebDavFormError> {
        self.settings(base)
    }
}

/// Matches the React card: only `http://` URLs grow the warning.
pub(crate) fn is_insecure_url(url: &str) -> bool {
    url.trim().to_ascii_lowercase().starts_with("http://")
}

/// The confirmation stays unusable until the backup password has been typed.
pub(crate) fn confirmation_disabled(busy: bool, backup_password: &str) -> bool {
    busy || backup_password.is_empty()
}

/// Test and upload need a server URL; the other fields are checked later.
pub(crate) fn server_actions_disabled(busy: bool, url: &str) -> bool {
    busy || url.trim().is_empty()
}

/// Where uploads go: the server's path with the remote folder's segments
/// appended, decoded for display the way `decodeURI` in `backupLocation` does.
pub(crate) fn webdav_location(server_url: &str, directory: &str) -> Option<String> {
    let url = parse_server_url(server_url).ok()?;
    let segments = split_remote_directory(directory).ok()?;
    let base_path = url.path().trim_end_matches('/');
    let mut path = String::from(base_path);
    for segment in segments {
        path.push('/');
        path.push_str(&segment);
    }
    path.push('/');
    let display_path = decode_uri(&path);
    Some(format!(
        "{}{display_path}",
        url.origin().ascii_serialization()
    ))
}

/// Decodes the escapes `decodeURI` decodes and keeps escaped reserved
/// punctuation readable as its escape, so the preview cannot invent a folder
/// separator or a query. Invalid UTF-8 leaves the path as typed.
fn decode_uri(path: &str) -> String {
    const RESERVED: &[u8] = b";/?:@&=+$,#";
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            let byte = high * 16 + low;
            if byte.is_ascii() && RESERVED.contains(&byte) {
                decoded.extend_from_slice(&bytes[index..index + 3]);
            } else {
                decoded.push(byte);
            }
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| path.to_string())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_http_warning_is_case_insensitive_and_ignores_surrounding_space() {
        assert!(is_insecure_url("  HTTP://dav.example.com "));
        assert!(!is_insecure_url("https://dav.example.com"));
        assert!(!is_insecure_url(""));
    }

    #[test]
    fn the_confirmation_is_disabled_until_a_backup_password_is_typed() {
        assert!(confirmation_disabled(false, ""));
        assert!(confirmation_disabled(true, "backup-secret"));
        assert!(!confirmation_disabled(false, "backup-secret"));
    }

    #[test]
    fn test_and_upload_need_a_non_blank_server_url() {
        assert!(server_actions_disabled(false, "   "));
        assert!(server_actions_disabled(true, "https://dav.example.com"));
        assert!(!server_actions_disabled(false, "https://dav.example.com"));
    }

    #[test]
    fn a_leading_slash_in_the_remote_folder_stays_under_the_server_path() {
        assert_eq!(
            webdav_location("https://dav.jianguoyun.com/dav/", "/team//backups/"),
            Some("https://dav.jianguoyun.com/dav/team/backups/".to_string())
        );
    }

    #[test]
    fn the_location_preview_decodes_percent_encoded_paths() {
        assert_eq!(
            webdav_location("https://dav.example.com/dav/%E4%B8%AD%E6%96%87", "backups"),
            Some("https://dav.example.com/dav/中文/backups/".to_string())
        );
    }

    #[test]
    fn the_location_preview_keeps_escaped_separators_escaped() {
        assert_eq!(
            webdav_location("https://dav.example.com/dav/", "a%2Fb"),
            Some("https://dav.example.com/dav/a%2Fb/".to_string())
        );
    }

    #[test]
    fn the_location_preview_rejects_unsafe_or_invalid_input() {
        assert_eq!(
            webdav_location("https://dav.example.com/dav/", "../outside"),
            None
        );
        assert_eq!(
            webdav_location("https://dav.example.com/dav/", "a\\b"),
            None
        );
        assert_eq!(
            webdav_location("ftp://dav.example.com/dav/", "backups"),
            None
        );
        assert_eq!(webdav_location("not a url", "backups"), None);
    }

    #[test]
    fn test_connection_does_not_require_the_encryption_confirmation() {
        let draft = WebDavDraft {
            url: "https://dav.example.com/dav/".to_string(),
            username: "user".to_string(),
            remote_directory: "backups".to_string(),
            retention: "7".to_string(),
            password: "server-secret".to_string(),
            backup_password: "backup-secret".to_string(),
            confirmation: "different".to_string(),
        };
        let base = WebDavBackupSettings::default();

        let (settings, password) = draft.test_connection(&base).expect("test connection");
        assert_eq!(settings.url, "https://dav.example.com/dav/");
        assert_eq!(password.as_deref(), Some("server-secret"));
        assert_eq!(
            draft.save(&base).unwrap_err(),
            WebDavFormError::PasswordMismatch
        );
    }

    #[test]
    fn a_saved_backup_password_stays_when_the_field_is_empty() {
        let draft = WebDavDraft {
            url: "https://dav.example.com/dav/".to_string(),
            username: "user".to_string(),
            remote_directory: "backups".to_string(),
            retention: "7".to_string(),
            password: String::new(),
            backup_password: String::new(),
            confirmation: String::new(),
        };
        let base = WebDavBackupSettings::default();

        let (_, password, backup_password) = draft.save(&base).expect("save");
        assert_eq!(password, None);
        assert_eq!(backup_password, None);
    }

    #[test]
    fn retention_stays_between_one_and_fifty() {
        let base = WebDavBackupSettings::default();
        for retention in ["0", "51", "", "many"] {
            let draft = WebDavDraft {
                retention: retention.to_string(),
                ..WebDavDraft::default()
            };
            assert_eq!(
                draft.test_connection(&base).unwrap_err(),
                WebDavFormError::RetentionInvalid
            );
        }
    }
}
