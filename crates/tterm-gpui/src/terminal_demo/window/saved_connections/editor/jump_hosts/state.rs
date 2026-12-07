//! The jump-host chain's rows, their values and the edits the cards make.
//!
//! A row keeps its draft plus the inputs that hold its manual fields, so Save
//! reads the text the user sees and validation can focus one exact field.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext as _, Context, Entity, Subscription, Window};
use tterm_core::profiles::launch::SavedSshProfileSummary;

use super::super::super::SavedConnectionsUi;
use super::super::super::profile::{AuthKind, DEFAULT_PORT, JumpHostDraft, JumpHostErrorField};
use super::super::state::EditorPlaceholders;

/// The most hops one chain may hold, matching the connection dialog.
pub(super) const MAX_JUMP_HOSTS: usize = 8;

/// A hop path the native picker can fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JumpHostPathField {
    /// The private key file of a key sign-in.
    KeyPath,
    /// The OpenSSH certificate beside that key.
    CertificatePath,
}

/// One hop's draft and the inputs that hold its manual fields.
pub(super) struct JumpHostRowState {
    pub(super) draft: JumpHostDraft,
    pub(super) host: Entity<InputState>,
    pub(super) port: Entity<InputState>,
    pub(super) username: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) key_path: Entity<InputState>,
    pub(super) key_passphrase: Entity<InputState>,
    pub(super) certificate_path: Entity<InputState>,
    /// Whether the vault already holds this hop's password.
    pub(crate) saved_password_available: bool,
    /// Whether an empty key field last showed the vault rather than a file.
    vault_chosen: bool,
    /// Redraws the editor when this hop's key path changes, so the save button
    /// follows whether the field holds anything.
    _key_path_observer: Option<Subscription>,
    /// Redraws the editor when the hop's password changes, so the saved
    /// badge follows whether the field is empty.
    _password_observer: Option<Subscription>,
}

impl JumpHostRowState {
    /// Builds the row's inputs from one draft and fills them.
    fn new(
        draft: JumpHostDraft,
        placeholders: &EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) -> Self {
        let host = cx.new(|cx| InputState::new(window, cx));
        let port = cx.new(|cx| InputState::new(window, cx));
        let username = cx.new(|cx| InputState::new(window, cx));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let key_path = cx.new(|cx| InputState::new(window, cx));
        let key_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let certificate_path = cx.new(|cx| InputState::new(window, cx));
        host.update(cx, |state, cx| {
            state.set_placeholder(placeholders.host.clone(), window, cx);
            state.set_value(draft.host.clone(), window, cx);
        });
        port.update(cx, |state, cx| {
            let value = if draft.port.trim().is_empty() {
                DEFAULT_PORT.to_string()
            } else {
                draft.port.clone()
            };
            state.set_value(value, window, cx);
        });
        username.update(cx, |state, cx| {
            state.set_placeholder(placeholders.username.clone(), window, cx);
            state.set_value(draft.username.clone(), window, cx);
        });
        password.update(cx, |state, cx| {
            let placeholder = if draft.saved_password_available {
                placeholders.saved_password.clone()
            } else {
                placeholders.password.clone()
            };
            state.set_placeholder(placeholder, window, cx);
            state.set_value(draft.password.clone(), window, cx);
        });
        key_path.update(cx, |state, cx| {
            state.set_placeholder("~/.ssh/id_rsa", window, cx);
            state.set_value(draft.key_path.clone(), window, cx);
        });
        key_passphrase.update(cx, |state, cx| {
            state.set_placeholder(placeholders.passphrase.clone(), window, cx);
            state.set_value(draft.key_passphrase.clone(), window, cx);
        });
        certificate_path.update(cx, |state, cx| {
            state.set_placeholder("~/.ssh/id_ed25519-cert.pub", window, cx);
            state.set_value(draft.certificate_path.clone(), window, cx);
        });
        let key_path_observer = Some(cx.observe(&key_path, |_, _, cx| cx.notify()));
        let password_observer = Some(cx.observe(&password, |_, _, cx| cx.notify()));
        let saved_password_available = draft.saved_password_available;
        Self {
            draft,
            host,
            port,
            username,
            password,
            key_path,
            key_passphrase,
            certificate_path,
            saved_password_available,
            vault_chosen: false,
            _key_path_observer: key_path_observer,
            _password_observer: password_observer,
        }
    }

    /// The hop as Save reads it: the draft with the inputs written over it.
    pub(super) fn values(&self, cx: &App) -> JumpHostDraft {
        let text = |state: &Entity<InputState>| state.read(cx).value().trim().to_string();
        let secret = |state: &Entity<InputState>| state.read(cx).value().to_string();
        let mut draft = self.draft.clone();
        draft.host = text(&self.host);
        draft.port = text(&self.port);
        draft.username = text(&self.username);
        draft.password = secret(&self.password);
        draft.key_path = text(&self.key_path);
        draft.key_passphrase = secret(&self.key_passphrase);
        draft.certificate_path = text(&self.certificate_path);
        draft.saved_password_available = self.saved_password_available;
        draft
    }

    /// Whether this hop is typed in and signs in with a password.
    pub(super) fn is_manual_password(&self) -> bool {
        self.draft.profile_id.trim().is_empty() && self.draft.auth == AuthKind::Password
    }

    /// The `user@host:port` summary the card's heading shows.
    pub(super) fn endpoint(&self, cx: &App) -> String {
        let username = self.username.read(cx).value().trim().to_string();
        let host = self.host.read(cx).value().trim().to_string();
        let port = self.port.read(cx).value().trim().to_string();
        format!(
            "{}@{}:{}",
            if username.is_empty() {
                "user"
            } else {
                &username
            },
            if host.is_empty() { "host" } else { &host },
            if port.is_empty() { "22" } else { &port },
        )
    }

    /// The input that holds one hop field, for focusing a validation error.
    pub(super) fn input(&self, field: JumpHostErrorField) -> &Entity<InputState> {
        match field {
            // A saved connection is chosen from chips rather than a field, so
            // the address is the nearest typed control to point at.
            JumpHostErrorField::Host | JumpHostErrorField::ProfileId => &self.host,
            JumpHostErrorField::Port => &self.port,
            JumpHostErrorField::Username => &self.username,
            JumpHostErrorField::KeyPath => &self.key_path,
            JumpHostErrorField::CertificatePath => &self.certificate_path,
        }
    }

    fn set_text(
        &self,
        entity: &Entity<InputState>,
        value: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        entity.update(cx, |state, cx| state.set_value(value, window, cx));
    }

    /// The key path input, which the vault picker reads and writes.
    pub(crate) fn key_path_input(&self) -> &Entity<InputState> {
        &self.key_path
    }

    /// Whether an empty key field last showed the vault.
    pub(crate) fn vault_chosen(&self) -> bool {
        self.vault_chosen
    }
}

/// The chain's rows and its on/off switch, held by the open editor.
#[derive(Default)]
pub(crate) struct JumpHostsEditorState {
    pub(crate) enabled: bool,
    pub(super) rows: Vec<JumpHostRowState>,
    /// Whether the inline "clear the whole chain" confirmation is open.
    pub(super) clear_confirm: bool,
    /// The hop path whose native picker is open, so a second click waits.
    pub(super) picking: Option<(usize, JumpHostPathField)>,
}

impl JumpHostsEditorState {
    /// Replaces the rows and switch from a loaded draft.
    pub(crate) fn apply(
        &mut self,
        enabled: bool,
        hops: &[JumpHostDraft],
        placeholders: &EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.enabled = enabled;
        self.rows = hops
            .iter()
            .map(|hop| JumpHostRowState::new(hop.clone(), placeholders, window, cx))
            .collect();
        self.picking = None;
    }

    /// The hops Save would write, whether or not the chain is switched on.
    pub(crate) fn values(&self, cx: &App) -> Vec<JumpHostDraft> {
        self.rows.iter().map(|row| row.values(cx)).collect()
    }

    /// Whether the chain is on and holds a typed-in password hop, so the form
    /// must still offer to remember its password.
    pub(crate) fn has_manual_password_hop(&self) -> bool {
        self.enabled && self.rows.iter().any(JumpHostRowState::is_manual_password)
    }

    /// Switches the chain on or off, adding a blank first hop when it is on
    /// and the chain is empty. Turning it off keeps every row.
    pub(super) fn set_enabled(
        &mut self,
        enabled: bool,
        placeholders: &EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.enabled = enabled;
        if enabled && self.rows.is_empty() {
            self.add(placeholders, window, cx);
        }
    }

    /// Appends one blank hop, up to [`MAX_JUMP_HOSTS`].
    pub(super) fn add(
        &mut self,
        placeholders: &EditorPlaceholders,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        if self.rows.len() >= MAX_JUMP_HOSTS {
            return;
        }
        self.rows.push(JumpHostRowState::new(
            JumpHostDraft::new_with_id(),
            placeholders,
            window,
            cx,
        ));
    }

    /// Removes one hop; removing the last one switches the chain off, as the
    /// connection dialog does.
    pub(super) fn remove(&mut self, index: usize) {
        if index >= self.rows.len() {
            return;
        }
        self.rows.remove(index);
        if self.rows.is_empty() {
            self.enabled = false;
        }
    }

    /// Removes every hop and switches the chain off, as the dialog's clear
    /// action does after its confirmation.
    pub(super) fn clear_hops(&mut self) {
        self.rows.clear();
        self.enabled = false;
        self.clear_confirm = false;
    }

    /// Moves one hop up or down the chain.
    pub(super) fn move_by(&mut self, index: usize, delta: isize) {
        let Some(target) = index.checked_add_signed(delta) else {
            return;
        };
        if index >= self.rows.len() || target >= self.rows.len() {
            return;
        }
        self.rows.swap(index, target);
    }

    /// Makes a hop log in as a saved connection, copying its address for
    /// display and for readers that only look at the fields.
    pub(super) fn select_profile(
        &mut self,
        index: usize,
        profile: &SavedSshProfileSummary,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        let host = profile.host.clone().unwrap_or_default();
        let port = profile.port.unwrap_or(DEFAULT_PORT).to_string();
        let username = profile.username.clone().unwrap_or_default();
        row.draft.profile_id = profile.id.clone();
        row.draft.host = host.clone();
        row.draft.port = port.clone();
        row.draft.username = username.clone();
        // Switching back to manual keeps the saved login method too.
        row.draft.auth = AuthKind::from_jump_host(profile.auth_method.as_deref());
        row.set_text(&row.host, host, window, cx);
        row.set_text(&row.port, port, window, cx);
        row.set_text(&row.username, username, window, cx);
    }

    /// Makes a hop typed in by hand, keeping the copied address it showed.
    pub(super) fn select_manual(&mut self, index: usize) {
        if let Some(row) = self.rows.get_mut(index) {
            row.draft.profile_id.clear();
        }
    }

    /// Changes one hop's sign-in method.
    pub(super) fn set_auth(&mut self, index: usize, auth: AuthKind) {
        if let Some(row) = self.rows.get_mut(index) {
            row.draft.auth = auth;
        }
    }

    /// Writes a path the native picker returned into one hop.
    pub(super) fn set_path(
        &mut self,
        index: usize,
        field: JumpHostPathField,
        path: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        match field {
            JumpHostPathField::KeyPath => {
                row.draft.key_path = path.clone();
                row.set_text(&row.key_path, path, window, cx);
            }
            JumpHostPathField::CertificatePath => {
                row.draft.certificate_path = path.clone();
                row.set_text(&row.certificate_path, path, window, cx);
            }
        }
    }

    /// The text one hop's key field holds.
    pub(crate) fn key_path_value(&self, index: usize, cx: &App) -> Option<String> {
        let row = self.rows.get(index)?;
        Some(row.key_path.read(cx).value().to_string())
    }

    /// The key path and typed passphrase one hop would send to the vault.
    pub(crate) fn key_material(&self, index: usize, cx: &App) -> Option<(String, String)> {
        let row = self.rows.get(index)?;
        Some((
            row.key_path.read(cx).value().trim().to_string(),
            row.key_passphrase.read(cx).value().to_string(),
        ))
    }

    /// Whether one hop's key field shows the vault.
    pub(crate) fn vault_chosen(&self, index: usize) -> Option<bool> {
        Some(self.rows.get(index)?.vault_chosen)
    }

    /// Switches one hop's key field between a file and the vault, clearing the
    /// path because a value for one source means nothing to the other.
    pub(crate) fn set_key_source(
        &mut self,
        index: usize,
        vault_chosen: bool,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        row.vault_chosen = vault_chosen;
        row.draft.key_path.clear();
        row.set_text(&row.key_path, String::new(), window, cx);
    }

    /// Points one hop at a key in the vault.
    pub(crate) fn set_vault_reference(
        &mut self,
        index: usize,
        reference: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let Some(row) = self.rows.get_mut(index) else {
            return;
        };
        row.vault_chosen = true;
        row.draft.key_path = reference.clone();
        row.set_text(&row.key_path, reference, window, cx);
    }

    /// Moves the keyboard to the hop field a validation error names.
    pub(crate) fn focus(
        &self,
        index: usize,
        field: JumpHostErrorField,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        if let Some(row) = self.rows.get(index) {
            row.input(field)
                .update(cx, |state, cx| state.focus(window, cx));
        }
    }
}
