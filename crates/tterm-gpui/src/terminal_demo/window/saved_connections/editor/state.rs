//! The saved SSH connection editor's fields, values and draft rules.
//!
//! The form edits the address, the group path, the sign-in method and the
//! connection options it shows. It never reads a saved secret back: the
//! password, passphrase and sudo password are only ever what the user typed in
//! this edit. Saving goes through [`super::super::profile`], and the draft it
//! writes is built from the values the form holds, so every option that was
//! not shown keeps what was loaded into it.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext as _, Context, Entity, ScrollHandle, Subscription, Window};
use tterm_core::config::tab_icons::TabIconStyle as SavedTabIconStyle;
use tterm_core::connections::profile_groups::normalize_group_path;
use tterm_core::proxy::ProxyChoice;
use tterm_core::workspace::tab_icons::TabIconStyle;

use super::super::SavedConnectionsUi;
use super::super::profile::{
    AuthKind, DEFAULT_ENCODING, DEFAULT_HIGHLIGHT_SET, DEFAULT_KEEPALIVE_COUNT_MAX,
    DEFAULT_KEEPALIVE_INTERVAL_SECS, DEFAULT_PORT, JumpHostDraft, ProfileDraft, TERMINAL_ENCODINGS,
};
use super::jump_hosts::state::JumpHostsEditorState;
use super::proxy::ProxyEditorState;
use super::test_connection::ConnectionTestState;
use super::vault_keys::VaultKeysEditorState;
use crate::tab_icon_picker::TabIconPicker;

/// The texts the picker translates before creating the fields.
pub(crate) struct EditorPlaceholders {
    pub(crate) name: String,
    pub(crate) host: String,
    pub(crate) username: String,
    pub(crate) group_path: String,
    /// The password field, normally the "Password" label.
    pub(crate) password: String,
    /// What the password field says while the vault already holds one.
    pub(crate) saved_password: String,
    pub(crate) passphrase: String,
    pub(crate) sudo_password: String,
    /// What the sudo password field says while the vault holds one.
    pub(crate) saved_sudo_password: String,
    /// What the sudo field says when a password login could reuse its
    /// password, as the reference form does.
    pub(crate) sudo_password_fallback: String,
    /// What the login-script field says while it is empty.
    pub(crate) login_script: String,
}

/// A field the editor holds an input for, so validation can focus it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorField {
    Name,
    Group,
    Host,
    Port,
    Username,
    Password,
    KeyPath,
    KeyPassphrase,
    CertificatePath,
    SudoPassword,
    KeepaliveInterval,
    KeepaliveCount,
    LoginScript,
}

/// The editable text and chosen options at the moment Save is pressed.
pub(crate) struct EditorValues {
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

/// One open editor. Dropping it drops every field's input state.
pub(crate) struct Editor {
    /// `None` creates a profile; `Some` edits that exact saved id.
    pub(super) id: Option<String>,
    /// Whether the loaded draft is a copy, so saving always creates a profile.
    pub(super) duplicate: bool,
    pub(super) name: Entity<InputState>,
    pub(super) group_path: Entity<InputState>,
    /// Redraws the editor as the group text changes, so the existing groups it
    /// offers follow what is typed.
    _group_observer: Option<Subscription>,
    pub(super) host: Entity<InputState>,
    pub(super) port: Entity<InputState>,
    pub(super) username: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) key_path: Entity<InputState>,
    pub(super) key_passphrase: Entity<InputState>,
    pub(super) certificate_path: Entity<InputState>,
    pub(super) sudo_password: Entity<InputState>,
    /// Redraws the editor when the password changes, so the saved-password
    /// badge follows whether the field is empty.
    _password_observer: Option<Subscription>,
    /// Unmarks a pending sudo-password removal as soon as a new one is typed.
    _sudo_password_observer: Option<Subscription>,
    pub(super) keepalive_interval: Entity<InputState>,
    pub(super) keepalive_count: Entity<InputState>,
    /// The jump-host chain and the proxy choice the form shows.
    pub(super) jump_hosts: JumpHostsEditorState,
    pub(super) proxy: ProxyEditorState,
    /// The vault key list and the key fields' source choices.
    pub(super) vault_keys: VaultKeysEditorState,
    /// The body's scroll position; a save never reads it.
    pub(super) body_scroll: ScrollHandle,
    pub(super) placeholders: EditorPlaceholders,
    /// The path the field held when editing loaded, for telling an untouched
    /// group from one the user typed or cleared.
    pub(super) loaded_group_path: String,
    pub(super) auth: AuthKind,
    /// One of [`INAL_ENCODINGS`].
    pub(super) encoding: String,
    pub(super) remember_password: bool,
    pub(super) agent_forward: bool,
    pub(super) sudo_autofill: bool,
    pub(super) clear_sudo_password: bool,
    pub(super) saved_password_available: bool,
    pub(super) saved_sudo_password_available: bool,
    /// The path field whose native picker is open, so a second click waits.
    pub(super) picking: Option<EditorField>,
    pub(super) loading: bool,
    pub(super) load_failed: bool,
    pub(super) saving: bool,
    /// Whether a successful save should open the new profile in a new tab.
    pub(super) connect_after_save: bool,
    pub(super) error: Option<String>,
    /// The session customization block and its login-script field.
    pub(super) session: SessionEditorState,
    /// The running or last finished connection test.
    pub(super) connection_test: ConnectionTestState,
}

impl Editor {
    /// Builds a blank editor and focuses the name field.
    pub(super) fn new(
        id: Option<String>,
        placeholders: EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let group_path = cx.new(|cx| InputState::new(window, cx));
        let host = cx.new(|cx| InputState::new(window, cx));
        let port = cx.new(|cx| InputState::new(window, cx));
        let username = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let key_path = cx.new(|cx| InputState::new(window, cx));
        let key_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let certificate_path = cx.new(|cx| InputState::new(window, cx));
        let sudo_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let keepalive_interval = cx.new(|cx| InputState::new(window, cx));
        let keepalive_count = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |state, cx| {
            state.set_placeholder(placeholders.name.clone(), window, cx);
            state.focus(window, cx);
        });
        group_path.update(cx, |state, cx| {
            state.set_placeholder(placeholders.group_path.clone(), window, cx);
        });
        host.update(cx, |state, cx| {
            state.set_placeholder(placeholders.host.clone(), window, cx);
        });
        port.update(cx, |state, cx| {
            state.set_value(DEFAULT_PORT.to_string(), window, cx);
        });
        username.update(cx, |state, cx| {
            state.set_placeholder(placeholders.username.clone(), window, cx);
        });
        password.update(cx, |state, cx| {
            state.set_placeholder(placeholders.password.clone(), window, cx);
        });
        key_path.update(cx, |state, cx| {
            state.set_placeholder("~/.ssh/id_rsa", window, cx);
        });
        key_passphrase.update(cx, |state, cx| {
            state.set_placeholder(placeholders.passphrase.clone(), window, cx);
        });
        certificate_path.update(cx, |state, cx| {
            state.set_placeholder("~/.ssh/id_ed25519-cert.pub", window, cx);
        });
        sudo_password.update(cx, |state, cx| {
            state.set_placeholder(placeholders.sudo_password.clone(), window, cx);
        });
        keepalive_interval.update(cx, |state, cx| {
            state.set_value(DEFAULT_KEEPALIVE_INTERVAL_SECS.to_string(), window, cx);
        });
        keepalive_count.update(cx, |state, cx| {
            state.set_value(DEFAULT_KEEPALIVE_COUNT_MAX.to_string(), window, cx);
        });
        let session = SessionEditorState::new(placeholders.login_script.clone(), window, cx);
        let mut vault_keys = VaultKeysEditorState::default();
        vault_keys.watch_main_key_path(&key_path, cx);
        let password_observer = Some(cx.observe(&password, |_, _, cx| cx.notify()));
        let group_observer = Some(cx.observe(&group_path, |_, _, cx| cx.notify()));
        let sudo_password_observer =
            Some(
                cx.observe_in(&sudo_password, window, |this, _, window, cx| {
                    this.editor_sudo_password_typed(window, cx);
                }),
            );
        let editor = Self {
            id,
            duplicate: false,
            name,
            group_path,
            _group_observer: group_observer,
            host,
            port,
            username,
            password,
            key_path,
            key_passphrase,
            certificate_path,
            sudo_password,
            _password_observer: password_observer,
            _sudo_password_observer: sudo_password_observer,
            keepalive_interval,
            keepalive_count,
            jump_hosts: JumpHostsEditorState::default(),
            proxy: ProxyEditorState::default(),
            vault_keys,
            body_scroll: ScrollHandle::default(),
            placeholders,
            loaded_group_path: String::new(),
            auth: AuthKind::Password,
            encoding: DEFAULT_ENCODING.to_string(),
            // A new connection remembers nothing until the user asks for it.
            remember_password: false,
            agent_forward: false,
            sudo_autofill: true,
            clear_sudo_password: false,
            saved_password_available: false,
            saved_sudo_password_available: false,
            picking: None,
            loading: false,
            load_failed: false,
            saving: false,
            connect_after_save: false,
            error: None,
            session,
            connection_test: ConnectionTestState::default(),
        };
        // A new form's password login can reuse its password for sudo.
        editor.refresh_sudo_password_placeholder(window, cx);
        editor
    }

    /// Reads trimmed field text, leaving the port default to [`build_draft`].
    pub(super) fn values(&self, cx: &App) -> EditorValues {
        let text = |state: &Entity<InputState>| state.read(cx).value().trim().to_string();
        // A secret is sent exactly as typed: trimming one would change it.
        let secret = |state: &Entity<InputState>| state.read(cx).value().to_string();
        let group_path = text(&self.group_path);
        let password = secret(&self.password);
        let sudo_password = secret(&self.sudo_password);
        let clear_sudo_password = self.clear_sudo_password && sudo_password.is_empty();
        let ignore_saved_password = self.saved_password_available
            && (self.auth != AuthKind::Password || !password.is_empty() || !self.remember_password);
        let session = self.session.values(cx);
        EditorValues {
            name: text(&self.name),
            host: text(&self.host),
            port: text(&self.port),
            username: text(&self.username),
            auth: self.auth,
            password,
            remember_password: self.remember_password,
            saved_password_available: self.saved_password_available,
            ignore_saved_password,
            key_path: text(&self.key_path),
            key_passphrase: secret(&self.key_passphrase),
            certificate_path: text(&self.certificate_path),
            agent_forward: self.agent_forward,
            sudo_autofill: self.sudo_autofill,
            sudo_password,
            // Typing a new password unmarks the removal, as the reference form
            // does when its clear button was used.
            clear_sudo_password,
            saved_sudo_password_available: self.saved_sudo_password_available,
            use_jump_host: self.jump_hosts.enabled,
            jump_hosts: self.jump_hosts.values(cx),
            proxy: self.proxy.choice().clone(),
            keepalive_interval_secs: text(&self.keepalive_interval),
            keepalive_count_max: text(&self.keepalive_count),
            encoding: self.encoding.clone(),
            terminal_theme: session.terminal_theme,
            highlight_set: session.highlight_set,
            login_script: session.login_script,
            ssh_shell_integration: session.ssh_shell_integration,
            session_log: session.session_log,
            sftp_start_directory: session.sftp_start_directory,
            tab_icon: session.tab_icon,
            group_changed: group_path_changed(&group_path, &self.loaded_group_path),
            group_path,
        }
    }

    /// Fills the fields from a loaded profile and moves focus to the name.
    pub(super) fn apply_draft(
        &mut self,
        draft: ProfileDraft,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.set_field(&self.name, draft.name.clone(), window, cx);
        self.loaded_group_path = draft.group_path.clone();
        self.set_field(&self.group_path, draft.group_path.clone(), window, cx);
        self.set_field(&self.host, draft.host.clone(), window, cx);
        let port = if draft.port.trim().is_empty() {
            DEFAULT_PORT.to_string()
        } else {
            draft.port.clone()
        };
        self.set_field(&self.port, port, window, cx);
        self.set_field(&self.username, draft.username.clone(), window, cx);
        self.set_field(&self.key_path, draft.key_path.clone(), window, cx);
        self.vault_keys.reset_for_draft();
        self.set_field(
            &self.certificate_path,
            draft.certificate_path.clone(),
            window,
            cx,
        );
        let keepalive_interval = if draft.keepalive_interval_secs.trim().is_empty() {
            DEFAULT_KEEPALIVE_INTERVAL_SECS.to_string()
        } else {
            draft.keepalive_interval_secs.clone()
        };
        self.set_field(&self.keepalive_interval, keepalive_interval, window, cx);
        let keepalive_count = if draft.keepalive_count_max.trim().is_empty() {
            DEFAULT_KEEPALIVE_COUNT_MAX.to_string()
        } else {
            draft.keepalive_count_max.clone()
        };
        self.set_field(&self.keepalive_count, keepalive_count, window, cx);
        // A secret is never read back, so an edit always starts without one.
        self.set_field(&self.password, String::new(), window, cx);
        self.set_field(&self.key_passphrase, String::new(), window, cx);
        self.set_field(&self.sudo_password, String::new(), window, cx);
        self.auth = draft.auth;
        self.encoding = normalize_encoding(&draft.encoding);
        self.remember_password = draft.remember_password;
        self.saved_password_available = draft.saved_password_available;
        self.agent_forward = draft.agent_forward;
        self.sudo_autofill = draft.sudo_autofill;
        self.saved_sudo_password_available = draft.saved_sudo_password_available;
        self.clear_sudo_password = false;
        self.jump_hosts.apply(
            draft.use_jump_host,
            &draft.jump_hosts,
            &self.placeholders,
            window,
            cx,
        );
        self.proxy.set_choice(draft.proxy.clone());
        // A picker still open for the previous draft must not write into the
        // fields that just replaced it.
        self.picking = None;
        self.session.apply_draft(&draft, window, cx);
        // A result for the profile this draft replaced must not paint here.
        self.connection_test.reset();
        self.loading = false;
        self.load_failed = false;
        self.refresh_password_placeholder(window, cx);
        self.refresh_sudo_password_placeholder(window, cx);
        self.focus(EditorField::Name, window, cx);
    }

    /// Returns the input that holds one field's text.
    pub(super) fn field_input(&self, field: EditorField) -> &Entity<InputState> {
        match field {
            EditorField::Name => &self.name,
            EditorField::Group => &self.group_path,
            EditorField::Host => &self.host,
            EditorField::Port => &self.port,
            EditorField::Username => &self.username,
            EditorField::Password => &self.password,
            EditorField::KeyPath => &self.key_path,
            EditorField::KeyPassphrase => &self.key_passphrase,
            EditorField::CertificatePath => &self.certificate_path,
            EditorField::SudoPassword => &self.sudo_password,
            EditorField::KeepaliveInterval => &self.keepalive_interval,
            EditorField::KeepaliveCount => &self.keepalive_count,
            EditorField::LoginScript => &self.session.login_script,
        }
    }

    /// Moves keyboard focus to one field.
    pub(super) fn focus(
        &self,
        field: EditorField,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.field_input(field)
            .update(cx, |state, cx| state.focus(window, cx));
    }

    /// Points the password field at the vault's saved password or at a new one.
    pub(super) fn refresh_password_placeholder(
        &self,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let placeholder = if self.saved_password_available {
            self.placeholders.saved_password.clone()
        } else {
            self.placeholders.password.clone()
        };
        self.password.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx)
        });
    }

    /// Points the sudo field at the saved sudo password, at the login
    /// password a password sign-in could reuse, or at a new one.
    pub(super) fn refresh_sudo_password_placeholder(
        &self,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let placeholder = if self.saved_sudo_password_available && !self.clear_sudo_password {
            self.placeholders.saved_sudo_password.clone()
        } else if self.auth == AuthKind::Password {
            self.placeholders.sudo_password_fallback.clone()
        } else {
            self.placeholders.sudo_password.clone()
        };
        self.sudo_password.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx)
        });
    }

    /// Whether an enabled hop is typed in and signs in with a password, so
    /// the form must still offer to remember it under a key or agent login.
    pub(super) fn has_manual_password_jump_host(&self) -> bool {
        self.jump_hosts.has_manual_password_hop()
    }

    fn set_field(
        &self,
        state: &Entity<InputState>,
        value: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        state.update(cx, |state, cx| state.set_value(value, window, cx));
    }
}

impl SavedConnectionsUi {
    /// Shows a draft error and moves the keyboard to the control it names:
    /// a top-level field, or the exact hop and field inside the chain.
    pub(super) fn fail_editor_error(
        &mut self,
        error: super::super::profile::ValidationError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let super::super::profile::ValidationError { field, message } = error;
        if let Some(field) = super::editor_field_for_draft_field(&field) {
            let message = self.editor_field_message(cx, field);
            self.fail_editor_field(field, message, window, cx);
            return;
        }
        if let Some(editor) = self.editor.as_mut() {
            editor.error = Some(message);
        }
        match field {
            super::super::profile::DraftField::JumpHost { index, field } => {
                if let Some(editor) = self.editor.as_ref() {
                    editor.jump_hosts.focus(index, field, window, cx);
                }
            }
            // Other errors, such as a duplicate name or an empty chain, have
            // no single control; the dialog's own focus handle takes over.
            _ => self.focus_handle.focus(window, cx),
        }
        cx.notify();
    }
}

/// The first field that stops a save, in the order the model validates them.
pub(crate) fn invalid_field(values: &EditorValues) -> Option<EditorField> {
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
        DEFAULT_PORT.to_string()
    } else {
        values.port.clone()
    }
}

/// A stored login script on one line, for the form's single-line field.
fn single_line_script(script: &str) -> String {
    script.replace(['\r', '\n'], " ")
}

/// Whether a host or user name holds text the model rejects.
fn has_whitespace_or_at(value: &str) -> bool {
    value.contains('@')
        || value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

/// The seven session choices the form edits, at the moment it reads them.
pub(crate) struct SessionEditorValues {
    pub(crate) terminal_theme: String,
    pub(crate) highlight_set: String,
    pub(crate) login_script: String,
    pub(crate) ssh_shell_integration: Option<bool>,
    pub(crate) session_log: Option<String>,
    pub(crate) sftp_start_directory: Option<String>,
    pub(crate) tab_icon: Option<SavedTabIconStyle>,
}

/// One editor's session choices. Dropping it drops the login-script field.
pub(super) struct SessionEditorState {
    /// Empty follows the app theme; otherwise a theme id.
    pub(super) terminal_theme: String,
    /// A highlight set id, `off`, or [`DEFAULT_HIGHLIGHT_SET`].
    pub(super) highlight_set: String,
    pub(super) login_script: Entity<InputState>,
    /// The script exactly as stored, line breaks included. The field is
    /// single-line, so the stored text is kept until the field is edited.
    login_script_text: String,
    /// What the field showed when the draft was loaded, so an untouched field
    /// keeps the stored line breaks.
    shown_login_script: String,
    /// `None` follows the app setting.
    pub(super) ssh_shell_integration: Option<bool>,
    /// `always`, `never` or `None` to follow the app setting.
    pub(super) session_log: Option<String>,
    /// `home`, `last`, `terminal` or `None` to follow the app setting.
    pub(super) sftp_start_directory: Option<String>,
    /// The icon and tint this connection's tabs show, as the profile stores
    /// them; `None` keeps the host's.
    pub(super) tab_icon: Option<SavedTabIconStyle>,
    /// Whether the icon row shows its picker.
    pub(super) tab_icon_open: bool,
    /// The icon and color picker, built the first time the row expands.
    pub(super) tab_icon_picker: Option<Entity<TabIconPicker>>,
}

impl SessionEditorState {
    /// Builds the blank block and its login-script field.
    pub(super) fn new(
        login_script_placeholder: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) -> Self {
        let login_script = cx.new(|cx| InputState::new(window, cx));
        // A placeholder cannot hold a line break, so it shows the first line.
        let placeholder = login_script_placeholder
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        login_script.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
        });
        Self {
            terminal_theme: String::new(),
            highlight_set: DEFAULT_HIGHLIGHT_SET.to_string(),
            login_script,
            login_script_text: String::new(),
            shown_login_script: String::new(),
            ssh_shell_integration: None,
            session_log: None,
            sftp_start_directory: None,
            tab_icon: None,
            tab_icon_open: false,
            tab_icon_picker: None,
        }
    }

    /// Reads the choices Save would write.
    pub(super) fn values(&self, cx: &App) -> SessionEditorValues {
        SessionEditorValues {
            terminal_theme: self.terminal_theme.clone(),
            highlight_set: self.highlight_set.clone(),
            login_script: self.login_script_value(cx),
            ssh_shell_integration: self.ssh_shell_integration,
            session_log: self.session_log.clone(),
            sftp_start_directory: self.sftp_start_directory.clone(),
            tab_icon: self.tab_icon.clone(),
        }
    }

    /// Fills the block from a loaded profile, keeping unknown ids as they are.
    pub(super) fn apply_draft(
        &mut self,
        draft: &ProfileDraft,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.terminal_theme = draft.terminal_theme.trim().to_string();
        let highlight_set = draft.highlight_set.trim();
        self.highlight_set = if highlight_set.is_empty() {
            DEFAULT_HIGHLIGHT_SET.to_string()
        } else {
            highlight_set.to_string()
        };
        self.login_script_text = draft.login_script.clone();
        self.shown_login_script = single_line_script(&draft.login_script);
        self.login_script.update(cx, |state, cx| {
            state.set_value(self.shown_login_script.clone(), window, cx);
        });
        self.ssh_shell_integration = draft.ssh_shell_integration;
        self.session_log = draft.session_log.clone();
        self.sftp_start_directory = draft.sftp_start_directory.clone();
        self.tab_icon = draft.tab_icon.clone();
        self.sync_tab_icon_picker(cx);
    }

    /// Shows the loaded icon in the picker, when the row already built one.
    fn sync_tab_icon_picker(&self, cx: &mut Context<SavedConnectionsUi>) {
        let Some(picker) = self.tab_icon_picker.as_ref() else {
            return;
        };
        let value = self.tab_icon.as_ref().map(picker_style);
        picker.update(cx, |picker, cx| picker.set_value(value, cx));
    }

    /// The script the form holds: the field's text once it was edited, and the
    /// stored script verbatim while the field still shows what loading wrote.
    fn login_script_value(&self, cx: &App) -> String {
        let typed = self.login_script.read(cx).value().to_string();
        if typed == self.shown_login_script {
            self.login_script_text.clone()
        } else {
            typed
        }
    }

    /// Chooses a tab icon and tint from the picker.
    ///
    /// `None` clears both, so the host's own icon shows again.
    pub(super) fn set_tab_icon_style(&mut self, style: Option<&TabIconStyle>) {
        self.tab_icon = style.map(saved_icon_style);
    }
}

/// The choice the picker edits, in the shape the icon rules read.
pub(super) fn picker_style(style: &SavedTabIconStyle) -> TabIconStyle {
    TabIconStyle {
        icon: style.icon.clone(),
        color: style.color.clone(),
    }
}

/// The same choice in the shape a saved profile stores.
pub(super) fn saved_icon_style(style: &TabIconStyle) -> SavedTabIconStyle {
    SavedTabIconStyle {
        icon: style.icon.clone(),
        color: style.color.clone(),
    }
}
