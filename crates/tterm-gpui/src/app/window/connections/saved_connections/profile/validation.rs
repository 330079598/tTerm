//! The saved SSH connection form's field rules.
//!
//! The rules live apart from the persistence code so the same text that is
//! checked on save can be checked before a connection test, and so every rule
//! names the form field it belongs to.

use rusqlite::Connection;
use std::collections::HashMap;

use tterm_core::connections::profile_groups::normalize_group_path;
use tterm_core::profiles::groups::{group_paths, list_groups};
use tterm_core::profiles::storage::{list_saved_profiles, normalize_profile};
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

use super::persist::NormalizedDraft;
use super::{
    AuthKind, DEFAULT_ENCODING, DEFAULT_HIGHLIGHT_SET, DEFAULT_KEEPALIVE_COUNT_MAX,
    DEFAULT_KEEPALIVE_INTERVAL_SECS, DEFAULT_PORT, DraftField, JumpHostDraft, JumpHostErrorField,
    ProfileDraft, ProfileKind, TERMINAL_ENCODINGS, ValidationError,
};

/// The checked values the persistence code stores.
pub(super) struct ValidatedFields {
    pub(super) name: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: String,
    pub(super) key_path: Option<String>,
    pub(super) certificate_path: Option<String>,
}

/// Validates the fields the draft's kind has: the address and sign-in fields
/// of an SSH host, or a serial port and the framing it opens with.
pub(super) fn validate_draft(draft: &ProfileDraft) -> Result<ValidatedFields, ValidationError> {
    match draft.kind {
        ProfileKind::Ssh => validate_ssh_draft(draft),
        ProfileKind::Telnet | ProfileKind::RawTcp => {
            let host = normalize_host(&draft.host)
                .map_err(|message| ValidationError::new(DraftField::Host, message))?;
            let port = normalize_port(&draft.port)
                .map_err(|message| ValidationError::new(DraftField::Port, message))?;
            let name = draft.name.trim();
            Ok(ValidatedFields {
                name: if name.is_empty() {
                    format!("{host}:{port}")
                } else {
                    name.to_owned()
                },
                host,
                port,
                username: String::new(),
                key_path: None,
                certificate_path: None,
            })
        }
        ProfileKind::Serial => validate_serial_draft(draft),
        ProfileKind::Local => {
            let local = draft.local.as_ref();
            if local.is_some_and(|v| {
                v.shell == "custom" && v.custom_path.as_deref().is_none_or(|x| x.trim().is_empty())
            }) {
                return Err(ValidationError::new(
                    DraftField::Name,
                    "Choose a program for the custom shell.",
                ));
            }
            let name = draft.name.trim();
            let default = local
                .and_then(|v| v.start_directory.as_deref())
                .and_then(|path| {
                    path.trim_end_matches(['/', '\\'])
                        .rsplit(['/', '\\'])
                        .next()
                })
                .filter(|name| !name.is_empty() && *name != "~")
                .or_else(|| local.map(|v| v.shell.as_str()))
                .unwrap_or("Local");
            Ok(ValidatedFields {
                name: if name.is_empty() { default } else { name }.to_owned(),
                host: String::new(),
                port: 0,
                username: String::new(),
                key_path: None,
                certificate_path: None,
            })
        }
    }
}

/// Validates the address, the sign-in fields and the enabled jump-host chain.
fn validate_ssh_draft(draft: &ProfileDraft) -> Result<ValidatedFields, ValidationError> {
    let host = normalize_host(&draft.host)
        .map_err(|message| ValidationError::new(DraftField::Host, message))?;
    let username = normalize_username(&draft.username)
        .map_err(|message| ValidationError::new(DraftField::Username, message))?;
    let port = normalize_port(&draft.port)
        .map_err(|message| ValidationError::new(DraftField::Port, message))?;
    let key_path = match draft.auth {
        AuthKind::Key => Some(
            normalize_key_path(&draft.key_path)
                .map_err(|message| ValidationError::new(DraftField::KeyPath, message))?,
        ),
        _ => None,
    };
    let certificate_path = match draft.auth {
        AuthKind::Key => normalize_certificate_path(&draft.certificate_path)
            .map_err(|message| ValidationError::new(DraftField::CertificatePath, message))?,
        _ => None,
    };
    validate_jump_hosts(draft)?;
    Ok(ValidatedFields {
        name: normalize_name(&draft.name, &username, &host),
        host,
        port,
        username,
        key_path,
        certificate_path,
    })
}

/// Validates that a serial draft names a port and opens it with settings a
/// serial port accepts. Host, user and key fields are not required: a serial
/// connection has none of them.
fn validate_serial_draft(draft: &ProfileDraft) -> Result<ValidatedFields, ValidationError> {
    let port = draft.serial.port.trim();
    if port.is_empty() {
        return Err(ValidationError::new(
            DraftField::SerialPort,
            "Choose a serial port to connect to.",
        ));
    }
    if draft.serial.baud_rate == 0 {
        return Err(ValidationError::new(
            DraftField::SerialBaudRate,
            "Enter a baud rate greater than 0.",
        ));
    }
    if !(5..=8).contains(&draft.serial.data_bits) {
        return Err(ValidationError::new(
            DraftField::SerialDataBits,
            "Data bits must be 5, 6, 7 or 8.",
        ));
    }
    if !matches!(draft.serial.stop_bits, 1 | 2) {
        return Err(ValidationError::new(
            DraftField::SerialStopBits,
            "Stop bits must be 1 or 2.",
        ));
    }
    Ok(ValidatedFields {
        name: normalize_serial_name(&draft.name, port),
        host: String::new(),
        port: DEFAULT_PORT,
        username: String::new(),
        key_path: None,
        certificate_path: None,
    })
}

/// Validates the chain only while it is in use, as the connection dialog does.
pub(super) fn validate_jump_hosts(draft: &ProfileDraft) -> Result<(), ValidationError> {
    if !draft.use_jump_host {
        return Ok(());
    }
    if draft.jump_hosts.is_empty() {
        return Err(ValidationError::new(
            DraftField::JumpHosts,
            "At least one jump host is required.",
        ));
    }
    let edited_id = draft
        .id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty());
    for (index, hop) in draft.jump_hosts.iter().enumerate() {
        let profile_id = hop.profile_id.trim();
        if !profile_id.is_empty() {
            // A saved connection was checked when it was saved, so only the
            // self-reference needs checking here.
            if edited_id == Some(profile_id) {
                return Err(jump_error(
                    index,
                    JumpHostErrorField::ProfileId,
                    "A jump host cannot use the connection being edited.",
                ));
            }
            continue;
        }
        validate_jump_host(index, hop)?;
    }
    Ok(())
}

fn validate_jump_host(index: usize, hop: &JumpHostDraft) -> Result<(), ValidationError> {
    normalize_host(&hop.host)
        .map_err(|message| jump_error(index, JumpHostErrorField::Host, message))?;
    normalize_username(&hop.username)
        .map_err(|message| jump_error(index, JumpHostErrorField::Username, message))?;
    normalize_port(&hop.port)
        .map_err(|message| jump_error(index, JumpHostErrorField::Port, message))?;
    if hop.auth == AuthKind::Key {
        normalize_key_path(&hop.key_path)
            .map_err(|message| jump_error(index, JumpHostErrorField::KeyPath, message))?;
        normalize_certificate_path(&hop.certificate_path)
            .map_err(|message| jump_error(index, JumpHostErrorField::CertificatePath, message))?;
    }
    Ok(())
}

fn jump_error(
    index: usize,
    field: JumpHostErrorField,
    message: impl std::fmt::Display,
) -> ValidationError {
    ValidationError::new(
        DraftField::JumpHost { index, field },
        format!("Jump host #{}: {message}", index + 1),
    )
}

/// Checks that no other saved connection in the target group has this name.
///
/// An unchanged group keeps the stored group id so a group that moved while
/// the form was open is compared as it is filed now, not as the draft's path
/// spells it.
pub(crate) fn ensure_unique_name(
    connection: &Connection,
    existing: Option<&SavedProfile>,
    draft: &NormalizedDraft,
) -> Result<(), String> {
    let groups = list_groups(connection)?;
    let stored = existing.map(|profile| {
        let mut profile = profile.clone();
        normalize_profile(&mut profile);
        profile
    });
    let target_group = if draft.draft.group_changed || stored.is_none() {
        normalize_group_path(&draft.draft.group_path)
    } else {
        stored
            .as_ref()
            .and_then(|profile| group_path_for(profile, &groups))
            .unwrap_or_default()
    };
    let profiles = list_saved_profiles(connection)?
        .into_iter()
        .map(|mut profile| {
            normalize_profile(&mut profile);
            profile
        })
        .collect::<Vec<_>>();
    check_duplicate_name(
        draft.draft.id.as_deref(),
        &draft.name,
        &target_group,
        &profiles,
        &groups,
    )
    .map_err(String::from)
}

/// Whether any other profile with this name is already filed in the group.
pub(crate) fn check_duplicate_name(
    draft_id: Option<&str>,
    name: &str,
    target_group: &str,
    profiles: &[SavedProfile],
    groups: &[ProfileGroup],
) -> Result<(), ValidationError> {
    let paths = group_paths(groups);
    let taken = profiles.iter().any(|other| {
        Some(other.id.as_str()) != draft_id
            && other.name == name
            && group_path_in(&paths, other).unwrap_or_default() == target_group
    });
    if taken {
        return Err(ValidationError::new(
            DraftField::Name,
            "A saved connection with this name already exists in this group.",
        ));
    }
    Ok(())
}

/// The path of the group a profile is filed in, including its parents.
pub(super) fn group_path_for(profile: &SavedProfile, groups: &[ProfileGroup]) -> Option<String> {
    group_path_in(&group_paths(groups), profile)
}

/// A profile's group path, looked up in an already computed path map.
fn group_path_in(paths: &HashMap<String, String>, profile: &SavedProfile) -> Option<String> {
    let group_id = profile
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    paths.get(group_id).cloned()
}

/// Trims the host and strips the brackets an IPv6 address may be typed with.
pub(super) fn normalize_host(raw: &str) -> Result<String, String> {
    let host = unbracketed(raw.trim());
    if host.is_empty() {
        return Err("Enter the server's host name or IP address.".to_string());
    }
    if host
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("The host name cannot contain spaces.".to_string());
    }
    if host.contains('@') {
        return Err("Enter only the host name or IP address, without a user name.".to_string());
    }
    if host.contains(['[', ']']) {
        return Err("Enter the server's host name or IP address.".to_string());
    }
    Ok(host.to_string())
}

/// Trims the user name and rejects text that cannot be a login name.
pub(super) fn normalize_username(raw: &str) -> Result<String, String> {
    let username = raw.trim();
    if username.is_empty() {
        return Err("Enter the user name.".to_string());
    }
    if username
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err("The user name cannot contain spaces.".to_string());
    }
    Ok(username.to_string())
}

/// Parses a port as its own field so an empty or invalid one is actionable.
pub(super) fn normalize_port(raw: &str) -> Result<u16, String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 5 || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("Enter a port from 1 to 65535.".to_string());
    }
    let port = raw
        .parse::<u16>()
        .map_err(|_| "Enter a port from 1 to 65535.".to_string())?;
    if port == 0 {
        return Err("Enter a port from 1 to 65535.".to_string());
    }
    Ok(port)
}

/// Trims a private key path and requires it for key sign-in.
pub(super) fn normalize_key_path(raw: &str) -> Result<String, String> {
    let path = raw.trim();
    if path.is_empty() {
        return Err("Choose the private key file to use for key authentication.".to_string());
    }
    if path.contains(['\0', '\n', '\r']) {
        return Err("The private key path must be on one line.".to_string());
    }
    Ok(path.to_string())
}

/// Trims a certificate path, leaving it unset when the field is empty.
pub(super) fn normalize_certificate_path(raw: &str) -> Result<Option<String>, String> {
    let path = raw.trim();
    if path.is_empty() {
        return Ok(None);
    }
    if path.contains(['\0', '\n', '\r']) {
        return Err("The certificate path must be on one line.".to_string());
    }
    Ok(Some(path.to_string()))
}

/// Uses the user's name, or the endpoint when they left the name blank.
pub(super) fn normalize_name(raw: &str, username: &str, host: &str) -> String {
    let name = raw.trim();
    if name.is_empty() {
        format!("{username}@{host}")
    } else {
        name.to_string()
    }
}

/// Uses the user's name, or the port's path when they left the name blank.
pub(super) fn normalize_serial_name(raw: &str, port: &str) -> String {
    let name = raw.trim();
    if name.is_empty() {
        port.to_string()
    } else {
        name.to_string()
    }
}

/// Trims an id and treats a blank one as absent, as the profile service does.
pub(super) fn normalized_id(id: Option<String>) -> Option<String> {
    id.map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

/// The host without the brackets an IPv6 address may be typed with.
pub(super) fn unbracketed(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
}

/// The keepalive interval as the backend accepts it, clamped to its range.
pub(super) fn normalize_keepalive_interval_secs(raw: &str) -> u32 {
    clamp_number(raw, 5, 3600, DEFAULT_KEEPALIVE_INTERVAL_SECS)
}

/// The keepalive miss count as the backend accepts it, clamped to its range.
pub(super) fn normalize_keepalive_count_max(raw: &str) -> u32 {
    clamp_number(raw, 1, 100, DEFAULT_KEEPALIVE_COUNT_MAX)
}

/// Rounds a positive number and clamps it, falling back on blank or bad text.
fn clamp_number(raw: &str, min: u32, max: u32, fallback: u32) -> u32 {
    match raw.trim().parse::<f64>() {
        Ok(value) if value.is_finite() && value > 0.0 => {
            // A cast saturates, so a huge number still ends at the maximum.
            (value.round() as u32).clamp(min, max)
        }
        _ => fallback,
    }
}

/// A stored charset label as one the form offers; anything else is UTF-8.
pub(super) fn normalize_encoding(value: Option<&str>) -> String {
    let label = value.map(|value| value.trim().to_ascii_lowercase());
    if let Some(label) = label
        && let Some(encoding) = TERMINAL_ENCODINGS
            .iter()
            .copied()
            .find(|encoding| *encoding == label.as_str())
    {
        return encoding.to_string();
    }
    DEFAULT_ENCODING.to_string()
}

/// The charset to store: omitted for UTF-8, the default.
pub(super) fn storage_encoding(encoding: &str) -> Option<String> {
    if encoding == DEFAULT_ENCODING {
        None
    } else {
        Some(encoding.to_string())
    }
}

/// A theme id to store; a blank field follows the app theme.
pub(super) fn normalize_theme(raw: &str) -> Option<String> {
    let theme = raw.trim();
    (!theme.is_empty()).then(|| theme.to_string())
}

/// The highlight set's id to store; `default` and blank follow the default set.
pub(super) fn normalize_highlight_set(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value == DEFAULT_HIGHLIGHT_SET {
        None
    } else {
        Some(value.to_string())
    }
}

/// The highlight set a stored profile shows in the form.
pub(super) fn highlight_set_for_form(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_HIGHLIGHT_SET)
        .to_string()
}

/// The login script to store, keeping the text exactly as the user typed it.
pub(super) fn normalize_login_script(raw: &str) -> Option<String> {
    (!raw.trim().is_empty()).then(|| raw.to_string())
}

/// A stored logging choice, or anything unknown, as the form shows it.
pub(super) fn normalize_session_log(value: Option<&str>) -> Option<String> {
    match value
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("always") => Some("always".to_string()),
        Some("never") => Some("never".to_string()),
        _ => None,
    }
}

/// A stored SFTP start directory, or anything unknown, as the form shows it.
pub(super) fn normalize_sftp_start_directory(value: Option<&str>) -> Option<String> {
    match value
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("home") => Some("home".to_string()),
        Some("last") => Some("last".to_string()),
        Some("terminal") => Some("terminal".to_string()),
        _ => None,
    }
}
