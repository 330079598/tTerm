//! Turning the saved SSH connection form into a stored profile and back.
//!
//! Loading reads the profile and the secret *key names* only; saving writes
//! the values the user typed in this edit and keeps everything the form does
//! not show.

use rusqlite::Connection;

use tterm_core::core::blocking::run_blocking;
use tterm_core::db;
use tterm_core::profiles::groups::list_groups;
use tterm_core::profiles::service;
use tterm_core::profiles::storage::{find_profile, get_profile, normalize_profile};
use tterm_core::profiles::types::{SavedJumpHost, SavedProfile};
use tterm_core::proxy::ProxyServer;
use tterm_core::proxy::storage::list_proxies;
use tterm_core::services::AppServices;

use super::validation::{
    ensure_unique_name, group_path_for, highlight_set_for_form, normalize_encoding,
    normalize_highlight_set, normalize_host, normalize_keepalive_count_max,
    normalize_keepalive_interval_secs, normalize_login_script, normalize_session_log,
    normalize_sftp_start_directory, normalize_theme, normalized_id, storage_encoding, unbracketed,
    validate_draft,
};
use super::{
    AuthKind, CONNECTION_TYPE, DEFAULT_KEEPALIVE_COUNT_MAX, DEFAULT_KEEPALIVE_INTERVAL_SECS,
    DEFAULT_PORT, ERR_NOT_FOUND, JumpHostDraft, ProfileDraft, ValidationError,
};

/// The trimmed and checked form, with the numbers and charset parsed once.
#[derive(Clone, Debug)]
pub(super) struct NormalizedDraft {
    pub(super) draft: ProfileDraft,
    pub(super) name: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) username: String,
    pub(super) key_path: Option<String>,
    pub(super) certificate_path: Option<String>,
    pub(super) keepalive_interval_secs: u32,
    pub(super) keepalive_count_max: u32,
    /// One of the offered charsets, already lowercased to its label.
    pub(super) encoding: String,
}

impl NormalizedDraft {
    pub(super) fn parse(mut draft: ProfileDraft) -> Result<Self, ValidationError> {
        let fields = validate_draft(&draft)?;
        draft.id = normalized_id(draft.id);
        draft.group_path = draft.group_path.trim().to_string();
        Ok(Self {
            name: fields.name,
            host: fields.host,
            port: fields.port,
            username: fields.username,
            key_path: fields.key_path,
            certificate_path: fields.certificate_path,
            keepalive_interval_secs: normalize_keepalive_interval_secs(
                &draft.keepalive_interval_secs,
            ),
            keepalive_count_max: normalize_keepalive_count_max(&draft.keepalive_count_max),
            encoding: normalize_encoding(Some(&draft.encoding)),
            draft,
        })
    }
}

/// Loads one profile, then reads the saved-secret key names without the
/// password itself.
pub(super) async fn load(services: &AppServices, id: String) -> Result<ProfileDraft, String> {
    let id = normalized_id(Some(id)).ok_or_else(|| ERR_NOT_FOUND.to_string())?;
    let secrets = services.shared.secrets.clone();
    // `saved_keys` reads the database itself, and the database lock is not
    // reentrant, so it must run after the profile read has released it. Both
    // reads stay on the blocking worker so the calling thread never waits on
    // SQLite.
    let (profile, saved_keys) = services
        .shared
        .runtime
        .spawn_blocking(move || {
            let profile = db::read(|connection| load_profile(connection, &id))?;
            let saved_keys = secrets.saved_keys()?;
            Ok::<_, String>((profile, saved_keys))
        })
        .await
        .map_err(|error| format!("Failed to read the saved SSH connection: {error}"))??;
    draft_from_profile(&profile, &saved_keys)
}

/// Validates the form, checks the name is free in its group, and saves it.
pub(super) async fn save(services: &AppServices, draft: ProfileDraft) -> Result<String, String> {
    let draft = NormalizedDraft::parse(draft).map_err(String::from)?;
    let runtime = services.shared.runtime.clone();
    let secrets = services.shared.secrets.clone();
    // The profile service uses the blocking worker itself. Run on the app's
    // runtime so that worker exists even when the form's task runs on GPUI's
    // executor.
    runtime
        .spawn(async move {
            let existing = match draft.draft.id.clone() {
                Some(id) => {
                    let profile =
                        run_blocking(move || find_profile(&id))
                            .await
                            .map_err(|error| {
                                format!("Failed to read the saved SSH connection: {error}")
                            })?;
                    Some(profile.ok_or_else(|| ERR_NOT_FOUND.to_string())?)
                }
                None => None,
            };
            let stored = existing.clone();
            let probe = draft.clone();
            run_blocking(move || {
                db::read(|connection| ensure_unique_name(connection, stored.as_ref(), &probe))
            })
            .await?;
            let profile = build_profile(existing.as_ref(), draft)?;
            let id = profile.id.clone();
            service::save_profile(&secrets, profile, None)
                .await
                .map_err(|error| format!("Failed to save the SSH connection: {error}"))?;
            Ok(id)
        })
        .await
        .map_err(|error| format!("Failed to save the SSH connection: {error}"))?
}

/// Reads the saved proxy servers on the blocking worker.
pub(super) async fn load_proxies(services: &AppServices) -> Result<Vec<ProxyServer>, String> {
    services
        .shared
        .runtime
        .spawn_blocking(|| db::read(list_proxies))
        .await
        .map_err(|error| format!("Failed to read the saved proxies: {error}"))?
}

/// Builds the profile that will be saved, keeping every field the form hides.
pub(super) fn build_profile(
    existing: Option<&SavedProfile>,
    draft: NormalizedDraft,
) -> Result<SavedProfile, String> {
    let existing = match (draft.draft.id.as_deref(), existing) {
        (Some(id), Some(profile)) => {
            if profile.id != id {
                return Err(ERR_NOT_FOUND.to_string());
            }
            Some((profile, editable_auth(profile)?))
        }
        (Some(_), None) => return Err(ERR_NOT_FOUND.to_string()),
        // A draft without an id is a new profile, even if an existing one is
        // passed by mistake; it must never overwrite that profile.
        (None, _) => None,
    };

    let identity_changed = existing.is_some_and(|(profile, _)| endpoint_changed(profile, &draft));
    let distro =
        existing.and_then(|(profile, _)| profile.distro_at(Some(&draft.host), Some(draft.port)));

    let mut profile = match existing {
        Some((profile, _)) => profile.clone(),
        None => new_profile(),
    };

    // Credentials belong to the endpoint they were entered for: changing the
    // address without typing a new password turns the main password off. A
    // typed-in hop keeps remembering on, because the service stores a hop's
    // password only while the profile remembers.
    let has_password_jump = draft.draft.use_jump_host
        && draft
            .draft
            .jump_hosts
            .iter()
            .any(|hop| hop.profile_id.trim().is_empty() && hop.auth == AuthKind::Password);
    let main_remembers = draft.draft.auth == AuthKind::Password
        && !(identity_changed && draft.draft.password.is_empty());
    let remember_password = draft.draft.remember_password && (main_remembers || has_password_jump);
    let keep_password = draft.draft.auth == AuthKind::Password
        && main_remembers
        && draft.draft.remember_password
        && !draft.draft.password.is_empty();
    let ignore_saved_password = identity_changed
        || draft.draft.ignore_saved_password
        || (draft.draft.auth == AuthKind::Password
            && !draft.draft.remember_password
            && draft.draft.saved_password_available
            && draft.draft.password.is_empty());
    let clear_sudo_password = draft.draft.clear_sudo_password
        || (identity_changed && draft.draft.sudo_password.is_empty());
    let keep_sudo_password =
        draft.draft.sudo_autofill && !clear_sudo_password && !draft.draft.sudo_password.is_empty();

    profile.name = draft.name;
    profile.host = Some(draft.host);
    profile.port = Some(draft.port);
    profile.username = Some(draft.username);
    profile.connection_type = CONNECTION_TYPE.to_string();
    profile.auth_method = Some(draft.draft.auth.as_str().to_string());
    profile.agent_forward = draft.draft.agent_forward;
    profile.password = keep_password.then(|| draft.draft.password.clone());
    profile.remember_password = remember_password;
    profile.ignore_saved_password = ignore_saved_password;
    profile.private_key_path = draft.key_path;
    profile.private_key_passphrase = None;
    profile.certificate_path = draft.certificate_path;
    profile.sudo_autofill = draft.draft.sudo_autofill;
    profile.sudo_password = keep_sudo_password.then(|| draft.draft.sudo_password.clone());
    profile.clear_sudo_password = clear_sudo_password;
    profile.keepalive_interval_secs = draft.keepalive_interval_secs;
    profile.keepalive_count_max = draft.keepalive_count_max;
    profile.encoding = storage_encoding(&draft.encoding);
    profile.terminal_theme = normalize_theme(&draft.draft.terminal_theme);
    profile.highlight_set = normalize_highlight_set(&draft.draft.highlight_set);
    profile.login_script = normalize_login_script(&draft.draft.login_script);
    profile.ssh_shell_integration = draft.draft.ssh_shell_integration;
    profile.session_log = normalize_session_log(draft.draft.session_log.as_deref());
    profile.sftp_start_directory =
        normalize_sftp_start_directory(draft.draft.sftp_start_directory.as_deref());
    profile.tab_icon = draft.draft.tab_icon.clone();
    profile.use_jump_host = Some(draft.draft.use_jump_host);
    // The chain is kept even while it is off, as the connection dialog does,
    // so turning it back on does not lose the hops.
    profile.jump_hosts = draft
        .draft
        .jump_hosts
        .iter()
        .map(|hop| saved_jump_host(hop, remember_password))
        .collect();
    profile.proxy = draft.draft.proxy.clone();
    profile.distro = distro;
    // An unchanged group keeps the stored id, so a group that moved or was
    // renamed while the form was open still receives this profile.
    profile.group_path = draft
        .draft
        .group_changed
        .then(|| draft.draft.group_path.clone());
    Ok(profile)
}

/// Builds the unsaved profile a connection test dials.
///
/// Unlike a save, the test profile carries the typed passwords and
/// passphrases even when they will not be remembered.
pub(super) fn build_test_profile(draft: ProfileDraft) -> Result<SavedProfile, String> {
    let draft = NormalizedDraft::parse(draft).map_err(String::from)?;
    let mut profile = new_profile();
    profile.id = draft.draft.id.clone().unwrap_or_else(super::new_profile_id);
    profile.name = draft.name;
    profile.host = Some(draft.host);
    profile.port = Some(draft.port);
    profile.username = Some(draft.username);
    profile.connection_type = CONNECTION_TYPE.to_string();
    profile.auth_method = Some(draft.draft.auth.as_str().to_string());
    profile.agent_forward = draft.draft.agent_forward;
    profile.password = (draft.draft.auth == AuthKind::Password && !draft.draft.password.is_empty())
        .then(|| draft.draft.password.clone());
    profile.remember_password = false;
    profile.ignore_saved_password = draft.draft.ignore_saved_password
        || (draft.draft.auth == AuthKind::Password
            && !draft.draft.remember_password
            && draft.draft.saved_password_available
            && draft.draft.password.is_empty());
    profile.private_key_path = draft.key_path;
    profile.private_key_passphrase = (draft.draft.auth == AuthKind::Key
        && !draft.draft.key_passphrase.is_empty())
    .then(|| draft.draft.key_passphrase.clone());
    profile.certificate_path = draft.certificate_path;
    profile.sudo_autofill = draft.draft.sudo_autofill;
    profile.keepalive_interval_secs = draft.keepalive_interval_secs;
    profile.keepalive_count_max = draft.keepalive_count_max;
    profile.use_jump_host = Some(draft.draft.use_jump_host);
    profile.jump_hosts = if draft.draft.use_jump_host {
        draft.draft.jump_hosts.iter().map(test_jump_host).collect()
    } else {
        Vec::new()
    };
    profile.proxy = draft.draft.proxy.clone();
    Ok(profile)
}

/// One saved hop with the password the profile's remember choice allows.
fn saved_jump_host(hop: &JumpHostDraft, remember_password: bool) -> SavedJumpHost {
    let profile_id = optional_text(&hop.profile_id);
    let key_auth = hop.auth == AuthKind::Key;
    SavedJumpHost {
        host: unbracketed(hop.host.trim()).to_string(),
        port: jump_port(&hop.port),
        username: hop.username.trim().to_string(),
        auth_method: hop.auth.as_str().to_string(),
        private_key_path: key_auth.then(|| optional_text(&hop.key_path)).flatten(),
        private_key_passphrase: None,
        certificate_path: key_auth
            .then(|| optional_text(&hop.certificate_path))
            .flatten(),
        password: (hop.auth == AuthKind::Password
            && profile_id.is_none()
            && remember_password
            && !hop.password.is_empty())
        .then(|| hop.password.clone()),
        profile_id,
    }
}

/// One hop of the unsaved test profile; typed secrets always cross over.
fn test_jump_host(hop: &JumpHostDraft) -> SavedJumpHost {
    let profile_id = optional_text(&hop.profile_id);
    let key_auth = hop.auth == AuthKind::Key;
    SavedJumpHost {
        host: unbracketed(hop.host.trim()).to_string(),
        port: jump_port(&hop.port),
        username: hop.username.trim().to_string(),
        auth_method: hop.auth.as_str().to_string(),
        private_key_path: key_auth.then(|| optional_text(&hop.key_path)).flatten(),
        private_key_passphrase: (key_auth && !hop.key_passphrase.is_empty())
            .then(|| hop.key_passphrase.clone()),
        certificate_path: key_auth
            .then(|| optional_text(&hop.certificate_path))
            .flatten(),
        password: (hop.auth == AuthKind::Password
            && profile_id.is_none()
            && !hop.password.is_empty())
        .then(|| hop.password.clone()),
        profile_id,
    }
}

/// A hop's stored port; a blank or invalid one keeps the default.
fn jump_port(raw: &str) -> u16 {
    raw.trim()
        .parse::<u16>()
        .ok()
        .filter(|port| *port > 0)
        .unwrap_or(DEFAULT_PORT)
}

/// A trimmed field as an optional stored value.
fn optional_text(raw: &str) -> Option<String> {
    let text = raw.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn new_profile() -> SavedProfile {
    SavedProfile {
        id: super::new_profile_id(),
        name: String::new(),
        group_id: None,
        group_path: None,
        legacy_group: String::new(),
        connection_type: CONNECTION_TYPE.to_string(),
        host: None,
        port: None,
        username: None,
        password: None,
        ignore_saved_password: false,
        remember_password: false,
        auth_method: None,
        agent_forward: false,
        private_key_path: None,
        private_key_passphrase: None,
        certificate_path: None,
        keepalive_interval_secs: DEFAULT_KEEPALIVE_INTERVAL_SECS,
        keepalive_count_max: DEFAULT_KEEPALIVE_COUNT_MAX,
        server_monitor_visible: false,
        use_jump_host: Some(false),
        legacy_jump_host: None,
        jump_hosts: Vec::new(),
        sudo_autofill: true,
        sudo_password: None,
        clear_sudo_password: false,
        encoding: None,
        terminal_theme: None,
        login_script: None,
        ssh_shell_integration: None,
        legacy_shell_integration: false,
        session_log: None,
        sftp_start_directory: None,
        highlight_set: None,
        proxy: tterm_core::proxy::ProxyChoice::Default,
        tab_icon: None,
        distro: None,
        serial: None,
        local_terminal: None,
    }
}

/// Reads one exact profile and its full group path under the shared database lock.
pub(super) fn load_profile(connection: &Connection, id: &str) -> Result<SavedProfile, String> {
    let mut profile = get_profile(connection, id)?.ok_or_else(|| ERR_NOT_FOUND.to_string())?;
    normalize_profile(&mut profile);
    let groups = list_groups(connection)?;
    profile.group_path = group_path_for(&profile, &groups);
    Ok(profile)
}

/// Reads the form's fields, including the saved-secret key names, without a
/// password or passphrase.
pub(super) fn draft_from_profile(
    profile: &SavedProfile,
    saved_keys: &[String],
) -> Result<ProfileDraft, String> {
    let auth = editable_auth(profile)?;
    let name_key = profile.name.trim();
    let saved_password_available = saved_keys
        .iter()
        .any(|key| key == &profile.id || (!name_key.is_empty() && key == name_key));
    let sudo_key = tterm_core::core::session::types::sudo_secret_key(&profile.id);
    let saved_sudo_password_available = saved_keys.iter().any(|key| key == &sudo_key);
    let jump_hosts = draft_jump_hosts(&profile.jump_hosts, profile, saved_keys);
    let remember_password = profile.remember_password
        || (auth == AuthKind::Password && saved_password_available)
        || jump_hosts.iter().any(|hop| hop.saved_password_available);
    Ok(ProfileDraft {
        id: Some(profile.id.clone()),
        name: profile.name.clone(),
        host: profile.host.clone().unwrap_or_default(),
        port: profile.port.unwrap_or(DEFAULT_PORT).to_string(),
        username: profile.username.clone().unwrap_or_default(),
        auth,
        password: String::new(),
        remember_password,
        saved_password_available,
        ignore_saved_password: profile.ignore_saved_password,
        agent_forward: profile.agent_forward,
        key_path: match auth {
            AuthKind::Key => profile.private_key_path.clone().unwrap_or_default(),
            _ => String::new(),
        },
        key_passphrase: String::new(),
        certificate_path: match auth {
            AuthKind::Key => profile.certificate_path.clone().unwrap_or_default(),
            _ => String::new(),
        },
        sudo_autofill: profile.sudo_autofill,
        sudo_password: String::new(),
        clear_sudo_password: false,
        saved_sudo_password_available,
        use_jump_host: profile.uses_jump_host(),
        jump_hosts,
        proxy: profile.proxy.clone(),
        keepalive_interval_secs: profile.keepalive_interval_secs.to_string(),
        keepalive_count_max: profile.keepalive_count_max.to_string(),
        encoding: normalize_encoding(profile.encoding.as_deref()),
        terminal_theme: profile.terminal_theme.clone().unwrap_or_default(),
        highlight_set: highlight_set_for_form(profile.highlight_set.as_deref()),
        login_script: profile.login_script.clone().unwrap_or_default(),
        ssh_shell_integration: profile.ssh_shell_integration,
        session_log: normalize_session_log(profile.session_log.as_deref()),
        sftp_start_directory: normalize_sftp_start_directory(
            profile.sftp_start_directory.as_deref(),
        ),
        tab_icon: profile.tab_icon.clone(),
        group_path: profile.group_path.clone().unwrap_or_default(),
        group_changed: false,
    })
}

/// The form's hops, with a stable row id derived from the stored order and no
/// secret read back. Each typed-in password hop also learns whether the vault
/// already holds its password, so the form can say so instead of asking again.
fn draft_jump_hosts(
    hosts: &[SavedJumpHost],
    profile: &SavedProfile,
    saved_keys: &[String],
) -> Vec<JumpHostDraft> {
    hosts
        .iter()
        .enumerate()
        .map(|(index, jump)| {
            let auth = AuthKind::from_jump_host(Some(jump.auth_method.as_str()));
            let profile_id = jump.profile_id.clone().unwrap_or_default();
            let saved_password_available = auth == AuthKind::Password
                && profile_id.trim().is_empty()
                && jump_host_password_saved(profile, jump, saved_keys);
            JumpHostDraft {
                id: format!("jump-{}", index + 1),
                host: jump.host.clone(),
                port: jump.port.to_string(),
                username: jump.username.clone(),
                auth,
                password: String::new(),
                key_path: jump.private_key_path.clone().unwrap_or_default(),
                key_passphrase: String::new(),
                certificate_path: jump.certificate_path.clone().unwrap_or_default(),
                profile_id,
                saved_password_available,
            }
        })
        .collect()
}

/// Whether the vault holds one hop's password under either key a connection
/// reads: the profile id the service writes today, or the profile name older
/// saves used.
fn jump_host_password_saved(
    profile: &SavedProfile,
    jump: &SavedJumpHost,
    saved_keys: &[String],
) -> bool {
    let by_id = tterm_core::core::session::types::jump_host_identity_secret_key(
        Some(profile.id.as_str()),
        profile.name.as_str(),
        &jump.host,
        jump.port,
        &jump.username,
    );
    if saved_keys.iter().any(|key| key == &by_id) {
        return true;
    }
    if profile.name.trim().is_empty() {
        return false;
    }
    let by_name = tterm_core::core::session::types::jump_host_identity_secret_key(
        None,
        profile.name.as_str(),
        &jump.host,
        jump.port,
        &jump.username,
    );
    saved_keys.iter().any(|key| key == &by_name)
}

/// The sign-in methods this form can represent; any other stored method is
/// rejected instead of being rewritten as a password.
fn editable_auth(profile: &SavedProfile) -> Result<AuthKind, String> {
    if profile.connection_type.trim() != CONNECTION_TYPE {
        return Err(super::ERR_NOT_SSH.to_string());
    }
    AuthKind::from_stored(profile.auth_method.as_deref())
}

fn endpoint_changed(stored: &SavedProfile, draft: &NormalizedDraft) -> bool {
    let host = stored
        .host
        .as_deref()
        .map(|host| normalize_host(host).unwrap_or_default())
        .unwrap_or_default();
    let username = stored
        .username
        .as_deref()
        .map(str::trim)
        .unwrap_or_default();
    host != draft.host.as_str()
        || stored.port.unwrap_or(DEFAULT_PORT) != draft.port
        || username != draft.username.as_str()
}
