//! The jump-host chain's rows, their values and the edits the cards make.
//!
//! A row keeps its draft plus the inputs that hold its manual fields, so Save
//! reads the text the user sees and validation can focus one exact field.

use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext as _, Context, Entity, Window};
use tterm_core::profiles::launch::SavedSshProfileSummary;

use super::super::super::SavedConnectionsUi;
use super::super::super::profile::{AuthKind, DEFAULT_PORT, JumpHostDraft, JumpHostErrorField};
use super::super::state::EditorPlaceholders;

/// The most hops one chain may hold, matching the connection dialog.
const MAX_JUMP_HOSTS: usize = 8;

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
            state.set_placeholder(placeholders.password.clone(), window, cx);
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
            state.set_value(draft.certificate_path.clone(), window, cx);
        });
        Self {
            draft,
            host,
            port,
            username,
            password,
            key_path,
            key_passphrase,
            certificate_path,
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
        draft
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
}

/// The chain's rows and its on/off switch, held by the open editor.
#[derive(Default)]
pub(crate) struct JumpHostsEditorState {
    pub(crate) enabled: bool,
    pub(super) rows: Vec<JumpHostRowState>,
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
