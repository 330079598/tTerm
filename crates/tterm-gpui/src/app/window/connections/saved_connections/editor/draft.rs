//! The values the saved-connection form holds and the draft it builds.
//!
//! The draft is built from the values the form read, so every option that was
//! not shown keeps what was loaded into it. A serial draft carries its port
//! and framing instead of an address, and its own rules say what a save needs.

use tterm_core::config::tab_icons::TabIconStyle as SavedTabIconStyle;
use tterm_core::connections::profile_groups::normalize_group_path;
use tterm_core::proxy::ProxyChoice;
use tterm_core::serial::SerialOptions;

use super::super::profile::{
    AuthKind, DEFAULT_ENCODING, DEFAULT_PORT, JumpHostDraft, ProfileDraft, ProfileKind,
    TERMINAL_ENCODINGS,
};
use super::state::EditorField;

/// The editable text and chosen options at the moment Save is pressed.
pub(crate) struct EditorValues {
    /// Whether these values describe an SSH host or a serial port.
    pub(crate) kind: ProfileKind,
    /// The serial port and framing; unused for an SSH draft.
    pub(crate) serial: SerialOptions,
    pub(crate) local: Option<tterm_core::profiles::types::LocalTerminalOptions>,
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) port: String,
    pub(crate) username: String,
    pub(crate) auth: AuthKind,
    /// Write-only: what the user typed in this edit, never read back.
    pub(crate) password: String,
    pub(crate) remember_password: bool,
    pub(crate) saved_password_available: bool,
    pub(crate) ignore_saved_password: bool,
    pub(crate) key_path: String,
    pub(crate) key_passphrase: String,
    pub(crate) certificate_path: String,
    pub(crate) agent_forward: bool,
    pub(crate) sudo_autofill: bool,
    pub(crate) sudo_password: String,
    pub(crate) clear_sudo_password: bool,
    pub(crate) saved_sudo_password_available: bool,
    /// Whether the saved jump-host chain is used for connections.
    pub(crate) use_jump_host: bool,
    /// The chain's hops in connection order, kept even while it is off.
    pub(crate) jump_hosts: Vec<JumpHostDraft>,
    /// Which proxy the first host is reached through.
    pub(crate) proxy: ProxyChoice,
    pub(crate) keepalive_interval_secs: String,
    pub(crate) keepalive_count_max: String,
    pub(crate) encoding: String,
    pub(crate) terminal_theme: String,
    pub(crate) highlight_set: String,
    pub(crate) login_script: String,
    pub(crate) ssh_shell_integration: Option<bool>,
    pub(crate) session_log: Option<String>,
    pub(crate) sftp_start_directory: Option<String>,
    /// The icon and color this connection's tabs show, as the profile stores
    /// them.
    pub(crate) tab_icon: Option<SavedTabIconStyle>,
    pub(crate) group_path: String,
    pub(crate) group_changed: bool,
}

/// The first field that stops a save, in the order the model validates them.
pub(crate) fn invalid_field(values: &EditorValues) -> Option<EditorField> {
    // A serial draft has no host, user or key field to check; the profile
    // rules validate its port and framing and name the field they failed on.
    if values.kind != ProfileKind::Ssh {
        return None;
    }
    if values.host.is_empty() || has_whitespace_or_at(&values.host) {
        return Some(EditorField::Host);
    }
    if values.username.is_empty() || has_whitespace_or_at(&values.username) {
        return Some(EditorField::Username);
    }
    let port = normalized_port(values);
    if port.parse::<u16>().ok().filter(|port| *port > 0).is_none() {
        return Some(EditorField::Port);
    }
    if values.auth == AuthKind::Key {
        if values.key_path.is_empty() {
            return Some(EditorField::KeyPath);
        }
        if values
            .certificate_path
            .chars()
            .any(|character| character.is_control())
        {
            return Some(EditorField::CertificatePath);
        }
    }
    None
}

/// Builds the model draft from the values the form read, defaulting the port.
pub(crate) fn build_draft(id: Option<String>, values: EditorValues) -> ProfileDraft {
    let port = normalized_port(&values);
    ProfileDraft {
        id,
        kind: values.kind,
        serial: values.serial,
        local: values.local,
        name: values.name,
        host: values.host,
        port,
        username: values.username,
        auth: values.auth,
        password: values.password,
        remember_password: values.remember_password,
        saved_password_available: values.saved_password_available,
        ignore_saved_password: values.ignore_saved_password,
        agent_forward: values.agent_forward,
        key_path: values.key_path,
        key_passphrase: values.key_passphrase,
        certificate_path: values.certificate_path,
        sudo_autofill: values.sudo_autofill,
        sudo_password: values.sudo_password,
        clear_sudo_password: values.clear_sudo_password,
        saved_sudo_password_available: values.saved_sudo_password_available,
        use_jump_host: values.use_jump_host,
        jump_hosts: values.jump_hosts,
        proxy: values.proxy,
        keepalive_interval_secs: values.keepalive_interval_secs,
        keepalive_count_max: values.keepalive_count_max,
        encoding: values.encoding,
        terminal_theme: values.terminal_theme,
        highlight_set: values.highlight_set,
        login_script: values.login_script,
        ssh_shell_integration: values.ssh_shell_integration,
        session_log: values.session_log,
        sftp_start_directory: values.sftp_start_directory,
        tab_icon: values.tab_icon,
        group_path: values.group_path,
        group_changed: values.group_changed,
    }
}

/// A stored charset label as one the form offers; anything else is UTF-8.
pub(crate) fn normalize_encoding(value: &str) -> String {
    let label = value.trim().to_ascii_lowercase();
    TERMINAL_ENCODINGS
        .iter()
        .copied()
        .find(|encoding| *encoding == label)
        .unwrap_or(DEFAULT_ENCODING)
        .to_string()
}

/// Whether a typed path names a different group than the one editing loaded.
/// The shared rules make ` Prod /Web ` and `Prod / Web` the same group.
pub(crate) fn group_path_changed(path: &str, loaded: &str) -> bool {
    normalize_group_path(path) != normalize_group_path(loaded)
}

fn normalized_port(values: &EditorValues) -> String {
    if values.port.is_empty() {
        match values.kind {
            ProfileKind::Telnet => "23".into(),
            ProfileKind::RawTcp => String::new(),
            _ => DEFAULT_PORT.to_string(),
        }
    } else {
        values.port.clone()
    }
}

/// Whether a host or user name holds text the model rejects.
fn has_whitespace_or_at(value: &str) -> bool {
    value.contains('@')
        || value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}
