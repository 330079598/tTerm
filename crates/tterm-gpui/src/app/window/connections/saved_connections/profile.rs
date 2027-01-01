//! The saved connection form's model, validation and persistence.
//!
//! The form edits the address, group path, sign-in method and the connection
//! options a saved SSH profile can carry. Passwords, passphrases and sudo
//! passwords are write-only: loading a profile never reads one back, and the
//! form only stores the values the user typed in this edit. The field rules
//! live in `validation` and the profile mapping in `persist`.

mod persist;
mod validation;

#[cfg(test)]
mod tests;

use tterm_core::config::tab_icons::TabIconStyle;
use tterm_core::profiles::types::{SavedProfile, TestConnectionResult};
use tterm_core::proxy::ProxyChoice;
use tterm_core::proxy::ProxyServer;
use tterm_core::serial::SerialOptions;
use tterm_core::serial::settings::default_serial_options;
use tterm_core::services::AppServices;

pub(crate) const CONNECTION_TYPE: &str = "ssh";
pub(crate) const SERIAL_CONNECTION_TYPE: &str = "serial";
pub(crate) const DEFAULT_PORT: u16 = 22;
// Matches the core profile defaults and `normalize_connection`'s fallback.
pub(crate) const DEFAULT_KEEPALIVE_INTERVAL_SECS: u32 = 15;
pub(crate) const DEFAULT_KEEPALIVE_COUNT_MAX: u32 = 3;
pub(crate) const DEFAULT_ENCODING: &str = "utf-8";
pub(crate) const DEFAULT_HIGHLIGHT_SET: &str = "default";
pub(crate) const ERR_NOT_FOUND: &str =
    "The saved connection no longer exists. Choose another saved connection.";
pub(crate) const ERR_NOT_EDITABLE: &str =
    "The saved connection type cannot be changed. Create a new connection instead.";
pub(crate) const ERR_UNSUPPORTED_AUTH: &str =
    "This SSH connection uses an authentication method this form cannot edit.";

/// The charsets the form offers, as WHATWG labels the backend resolves.
pub const TERMINAL_ENCODINGS: [&str; 10] = [
    "utf-8",
    "gbk",
    "gb18030",
    "big5",
    "shift_jis",
    "euc-jp",
    "euc-kr",
    "windows-1252",
    "windows-1251",
    "koi8-r",
];

/// The kind of connection the form creates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileKind {
    /// An SSH connection with a host, a user and a sign-in method.
    #[default]
    Ssh,
    /// A serial port with its line settings.
    Serial,
    /// An unencrypted Telnet session.
    Telnet,
    /// A direct TCP byte stream.
    RawTcp,
    /// A local shell with its own working directory and startup commands.
    Local,
}

impl ProfileKind {
    /// Whether the form requires just a host and port.
    pub fn is_plain_tcp(self) -> bool {
        matches!(self, Self::Telnet | Self::RawTcp)
    }

    /// The value a saved profile stores for this kind.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ssh => CONNECTION_TYPE,
            Self::Telnet => "telnet",
            Self::RawTcp => "tcp",
            Self::Serial => SERIAL_CONNECTION_TYPE,
            Self::Local => "terminal",
        }
    }
}

/// The sign-in method the form offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthKind {
    /// A password typed in the form or read from the vault.
    #[default]
    Password,
    /// A private key file, optionally with a passphrase and certificate.
    Key,
    /// The local SSH agent.
    Agent,
    /// The server's own prompts, answered during the connection.
    Interactive,
}

impl AuthKind {
    /// The value a saved profile stores for this method.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
            Self::Interactive => "interactive",
        }
    }

    /// The method a saved profile names. An unknown method is rejected
    /// instead of being rewritten as a different sign-in.
    pub(crate) fn from_stored(method: Option<&str>) -> Result<Self, String> {
        match method {
            None | Some("password") => Ok(Self::Password),
            Some("key") => Ok(Self::Key),
            Some("agent") => Ok(Self::Agent),
            Some("interactive") => Ok(Self::Interactive),
            Some(_) => Err(ERR_UNSUPPORTED_AUTH.to_string()),
        }
    }

    /// The method a saved jump host names. Unlike the edited profile, an
    /// unknown jump-host method falls back to a password, as the dialog does.
    pub(crate) fn from_jump_host(method: Option<&str>) -> Self {
        match method {
            Some("key") => Self::Key,
            Some("agent") => Self::Agent,
            Some("interactive") => Self::Interactive,
            None | Some(_) => Self::Password,
        }
    }
}

/// One jump host as the form holds it before validation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHostDraft {
    /// The form's own id for the row; it is not the saved hop's identity.
    pub id: String,
    /// The hop's host name or IP address.
    pub host: String,
    /// The hop's port as typed.
    pub port: String,
    /// The user to log in as on the hop.
    pub username: String,
    /// The hop's own sign-in method.
    pub auth: AuthKind,
    /// Write-only, like the profile's password.
    pub password: String,
    /// The hop's private key file when `auth` is [`AuthKind::Key`].
    pub key_path: String,
    /// Write-only, like the profile's key passphrase.
    pub key_passphrase: String,
    /// The hop's OpenSSH certificate when `auth` is [`AuthKind::Key`].
    pub certificate_path: String,
    /// A saved connection this hop logs in as; empty when it is typed in.
    pub profile_id: String,
    /// Whether the vault holds a password for this typed-in hop. Loading
    /// reads only the key list, never the password itself.
    pub(crate) saved_password_available: bool,
}

impl Default for JumpHostDraft {
    fn default() -> Self {
        Self {
            id: String::new(),
            host: String::new(),
            port: DEFAULT_PORT.to_string(),
            username: String::new(),
            auth: AuthKind::Password,
            password: String::new(),
            key_path: String::new(),
            key_passphrase: String::new(),
            certificate_path: String::new(),
            profile_id: String::new(),
            saved_password_available: false,
        }
    }
}

impl JumpHostDraft {
    /// A blank hop with a fresh row id the form can focus and key errors by.
    pub fn new_with_id() -> Self {
        Self {
            id: new_profile_id(),
            ..Self::default()
        }
    }
}

/// The jump-host field a validation error belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpHostErrorField {
    /// The saved connection the hop refers to.
    ProfileId,
    Host,
    Port,
    Username,
    KeyPath,
    CertificatePath,
}

/// The form field a validation error belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftField {
    /// The saved connection's name, including a duplicate in its group.
    Name,
    /// The target host name or address.
    Host,
    /// The target port.
    Port,
    /// The target user name.
    Username,
    /// The private key path.
    KeyPath,
    /// The OpenSSH certificate path.
    CertificatePath,
    /// The serial port's name or path.
    SerialPort,
    /// The serial port's baud rate.
    SerialBaudRate,
    /// The serial port's data-bit count.
    SerialDataBits,
    /// The serial port's stop-bit count.
    SerialStopBits,
    /// The chain as a whole, such as when it is enabled but empty.
    JumpHosts,
    /// One hop, by its position in the chain and the field that failed.
    JumpHost {
        index: usize,
        field: JumpHostErrorField,
    },
}

/// A validation failure the form can point at one of its fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    /// The form field the user should look at.
    pub field: DraftField,
    /// The actionable text the form shows beside it.
    pub message: String,
}

impl ValidationError {
    pub(crate) fn new(field: DraftField, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<ValidationError> for String {
    fn from(error: ValidationError) -> Self {
        error.to_string()
    }
}

/// What the saved SSH connection form holds before validation.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileDraft {
    /// The exact profile being edited; `None` creates one.
    pub id: Option<String>,
    /// Whether the draft describes an SSH host or a serial port.
    pub kind: ProfileKind,
    /// The name shown in the picker; blank falls back to the endpoint.
    pub name: String,
    /// The serial port and its line settings; unused for SSH drafts.
    pub serial: SerialOptions,
    /// Shell settings used only by a local connection.
    pub local: Option<tterm_core::profiles::types::LocalTerminalOptions>,
    /// The target host name or IP address.
    pub host: String,
    /// The target port as typed.
    pub port: String,
    /// The user to log in as.
    pub username: String,
    /// The target's sign-in method.
    pub auth: AuthKind,
    /// Write-only: written to the stored profile only when remembering it.
    pub password: String,
    /// Keep the password in the vault for the next connection.
    pub remember_password: bool,
    /// Whether the vault holds a saved password for this connection. Loading
    /// reads only the key list, never the password itself.
    pub saved_password_available: bool,
    /// Ask the connection to skip the saved password and prompt instead.
    pub ignore_saved_password: bool,
    /// Forward the local SSH agent to the target host.
    pub agent_forward: bool,
    /// The key file when `auth` is [`AuthKind::Key`]; cleared otherwise.
    pub key_path: String,
    /// Write-only: sent to a connection test and never stored with a profile.
    pub key_passphrase: String,
    /// OpenSSH certificate for the key; empty uses `<key>-cert.pub` beside it.
    pub certificate_path: String,
    /// Offer to fill the saved sudo password when a sudo prompt appears.
    pub sudo_autofill: bool,
    /// Write-only: stored only when autofill is on and the field has text.
    pub sudo_password: String,
    /// Remove the stored sudo password on save.
    pub clear_sudo_password: bool,
    /// Whether the vault holds a sudo password for this connection.
    pub saved_sudo_password_available: bool,
    /// Whether the saved jump-host chain is used for connections.
    pub use_jump_host: bool,
    /// The chain's hops, in the order the connection walks them.
    pub jump_hosts: Vec<JumpHostDraft>,
    /// Which proxy the first host is reached through.
    pub proxy: ProxyChoice,
    /// The keepalive interval field, normalized on save.
    pub keepalive_interval_secs: String,
    /// The keepalive miss count field, normalized on save.
    pub keepalive_count_max: String,
    /// One of [`TERMINAL_ENCODINGS`]; anything else reads as UTF-8.
    pub encoding: String,
    /// Theme id for this connection's terminal colors; empty follows the app theme.
    pub terminal_theme: String,
    /// The keyword highlight set's id, or `off`, `default` or empty for the
    /// default set.
    pub highlight_set: String,
    /// Commands typed into the remote shell once it is ready.
    pub login_script: String,
    /// Whether this connection starts shell integration; `None` follows the
    /// app setting.
    pub ssh_shell_integration: Option<bool>,
    /// Whether sessions are logged: `always` or `never`; `None` follows the
    /// app setting.
    pub session_log: Option<String>,
    /// Where the SFTP drawer opens: `home`, `last` or `terminal`; `None` follows
    /// the app setting.
    pub sftp_start_directory: Option<String>,
    /// The icon and color this connection's tabs show.
    pub tab_icon: Option<TabIconStyle>,
    /// Where to file the profile: group names from the top, separated by `/`.
    /// Blank leaves it ungrouped, and missing groups are created on save.
    pub group_path: String,
    /// Whether the form changed the group path. An unchanged one keeps the
    /// stored group id even if that group moved while the form was open.
    pub(super) group_changed: bool,
}

impl Default for ProfileDraft {
    fn default() -> Self {
        Self {
            id: None,
            kind: ProfileKind::Ssh,
            local: None,
            name: String::new(),
            serial: default_serial_options(),
            host: String::new(),
            port: DEFAULT_PORT.to_string(),
            username: String::new(),
            auth: AuthKind::Password,
            password: String::new(),
            remember_password: false,
            saved_password_available: false,
            ignore_saved_password: false,
            agent_forward: false,
            key_path: String::new(),
            key_passphrase: String::new(),
            certificate_path: String::new(),
            sudo_autofill: true,
            sudo_password: String::new(),
            clear_sudo_password: false,
            saved_sudo_password_available: false,
            use_jump_host: false,
            jump_hosts: Vec::new(),
            proxy: ProxyChoice::Default,
            keepalive_interval_secs: DEFAULT_KEEPALIVE_INTERVAL_SECS.to_string(),
            keepalive_count_max: DEFAULT_KEEPALIVE_COUNT_MAX.to_string(),
            encoding: DEFAULT_ENCODING.to_string(),
            terminal_theme: String::new(),
            highlight_set: DEFAULT_HIGHLIGHT_SET.to_string(),
            login_script: String::new(),
            ssh_shell_integration: None,
            session_log: None,
            sftp_start_directory: None,
            tab_icon: None,
            group_path: String::new(),
            group_changed: false,
        }
    }
}

/// Validates the form's fields and its jump-host chain.
pub fn validate_draft(draft: &ProfileDraft) -> Result<(), ValidationError> {
    validation::validate_draft(draft).map(|_| ())
}

/// Loads one saved SSH or serial profile into the form without reading any secret.
pub async fn load(services: &AppServices, id: String) -> Result<ProfileDraft, String> {
    persist::load(services, id).await
}

/// Validates the form and saves it through the profile service.
///
/// The exact id that was saved is returned. A draft without an id always
/// creates a new profile; a draft with an id updates only that profile and
/// fails when it no longer exists or is not an SSH or serial connection.
pub async fn save(
    services: &AppServices,
    draft: ProfileDraft,
    typed_tab: Option<String>,
) -> Result<SavedProfile, String> {
    persist::save(services, draft, typed_tab).await
}

/// Reads the saved proxy servers the form's picker offers.
pub async fn load_proxies(services: &AppServices) -> Result<Vec<ProxyServer>, String> {
    persist::load_proxies(services).await
}

/// Builds the unsaved profile a connection test dials.
///
/// The test profile carries the passwords and passphrases typed into the form
/// even when the user chose not to remember the password, but it never
/// changes the stored profile.
pub fn build_test_profile(draft: ProfileDraft) -> Result<SavedProfile, String> {
    persist::build_test_profile(draft)
}

/// Dials the form's values once and reports whether the connection works.
pub async fn test_connection(
    services: &AppServices,
    draft: ProfileDraft,
) -> Result<TestConnectionResult, String> {
    let profile = build_test_profile(draft)?;
    let connection = tterm_core::connection_context::connection(services);
    let secrets = services.shared.secrets.clone();
    services
        .shared
        .runtime
        .spawn(async move {
            tterm_core::profiles::service::test_connection(connection, profile, None, &secrets)
                .await
        })
        .await
        .map_err(|error| format!("Failed to test the SSH connection: {error}"))?
}

/// Preserve the endpoint, key and jump hosts without transferring a profile id or secrets.
pub(super) fn draft_from_quick_profile(profile: SavedProfile) -> ProfileDraft {
    if let Ok(mut draft) = persist::draft_from_profile(&profile, &[]) {
        draft.id = None;
        return draft;
    }
    ProfileDraft {
        id: None,
        name: profile.name,
        host: profile.host.unwrap_or_default(),
        port: profile
            .port
            .map(|port| port.to_string())
            .unwrap_or_else(|| DEFAULT_PORT.to_string()),
        username: profile.username.unwrap_or_default(),
        auth: AuthKind::Password,
        ..ProfileDraft::default()
    }
}

/// A fresh id from the UUID v4 generator the other saved models use.
///
/// New profiles and new jump-host rows share it. Core has no profile-specific
/// id helper yet; reusing the saved local shell helper keeps one id format
/// across the database instead of adding a second.
fn new_profile_id() -> String {
    tterm_core::workspace::local_shells::saved::new_local_shell_id()
}

// The proxy picker, the test action and the jump-host rows land with the
// editor's UI commit. Linking the executor API here keeps it compiled and
// type-checked until that commit calls it.
const _: () = {
    let _ = validate_draft;
    let _ = build_test_profile;
    let _ = test_connection;
    let _ = load_proxies;
    let _ = JumpHostDraft::new_with_id;
};

/// Seed a new profile from the selected tab, including a custom local shell.
pub(super) fn tab_draft(tab: &tterm_core::workspace::tab::Tab) -> ProfileDraft {
    use tterm_core::profiles::types::LocalTerminalOptions;
    if tab.tab_type != tterm_core::workspace::tab::TabType::Terminal {
        return draft_from_quick_profile(
            tterm_core::connections::quick_connect::draft_profile_from_tab(tab),
        );
    }
    let field = |name: &str| {
        tab.connection
            .as_ref()?
            .saved_field(name)?
            .as_str()
            .map(str::to_owned)
    };
    ProfileDraft {
        kind: ProfileKind::Local,
        name: tab.title.clone(),
        local: Some(LocalTerminalOptions {
            shell: field("terminalShell").unwrap_or_else(|| "auto".into()),
            custom_path: field("terminalShellCustomPath"),
            custom_args: field("terminalShellCustomArgs"),
            shell_id: field("terminalShellId"),
            wsl_distro: field("terminalShellWslDistro"),
            start_directory: field("cwd"),
        }),
        ..Default::default()
    }
}
