//! The saved SSH connection editor's actions and lifecycle.
//!
//! Opening, loading, saving, cancelling and every change the dialog's controls
//! make are here. The fields and draft rules live in [`state`], the two halves
//! of the dialog in [`view`] and [`auth_view`], the session choices in
//! [`session_view`] and the connection test in [`test_connection`].

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Context, PathPromptOptions, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};

use super::SavedConnectionsUi;
use super::profile::{AuthKind, ProfileDraft, ProfileKind};

mod auth_view;
mod draft;
mod duplicate;
mod jump_hosts;
#[cfg(test)]
mod jump_proxy_tests;
mod local;
mod mcp_access;
mod proxy;
mod serial;
#[cfg(test)]
mod serial_tests;
mod serial_view;
#[cfg(test)]
mod session_test_tests;
pub(super) mod session_view;
// The picker holds the open editor, so the module that defines it must be
// nameable one level up; the fields and methods stay inside `editor`.
pub(super) mod state;
pub(super) mod test_connection;
#[cfg(test)]
mod tests;
mod vault_keys;
#[cfg(test)]
mod vault_keys_tests;
mod view;

use self::draft::{build_draft, group_path_changed, invalid_field, normalize_encoding};
use self::state::{Editor, EditorField};

pub(super) const EDITOR_GROUP_ID: &str = "saved-connections-editor-group";
pub(super) const EDITOR_GROUP_OPTION_PREFIX: &str = "saved-connections-editor-group-option-";
pub(super) const EDITOR_SAVE_AND_CONNECT_ID: &str = "saved-connections-editor-save-and-connect";
pub(super) const EDITOR_AUTH_AGENT_ID: &str = "saved-connections-editor-auth-agent";
pub(super) const EDITOR_AUTH_INTERACTIVE_ID: &str = "saved-connections-editor-auth-interactive";
pub(super) const EDITOR_PASSWORD_ID: &str = "saved-connections-editor-password";
pub(super) const EDITOR_REMEMBER_PASSWORD_ID: &str = "saved-connections-editor-remember-password";
pub(super) const EDITOR_SAVED_PASSWORD_ID: &str = "saved-connections-editor-saved-password";
pub(super) const EDITOR_SAVED_PASSWORD_HINT_ID: &str =
    "saved-connections-editor-saved-password-hint";
pub(super) const EDITOR_KEY_PASSPHRASE_ID: &str = "saved-connections-editor-key-passphrase";
pub(super) const EDITOR_CERTIFICATE_PATH_ID: &str = "saved-connections-editor-certificate-path";
pub(super) const EDITOR_CERTIFICATE_PATH_HINT_ID: &str =
    "saved-connections-editor-certificate-hint";
pub(super) const EDITOR_BROWSE_KEY_ID: &str = "saved-connections-editor-browse-key";
pub(super) const EDITOR_SAVE_KEY_TO_VAULT_ID: &str = "saved-connections-editor-save-key-to-vault";
pub(super) const EDITOR_KEY_SOURCE_FILE_ID: &str = "saved-connections-editor-key-source-file";
pub(super) const EDITOR_KEY_SOURCE_VAULT_ID: &str = "saved-connections-editor-key-source-vault";
pub(super) const EDITOR_VAULT_KEY_HINT_ID: &str = "saved-connections-editor-vault-key-hint";
pub(super) const EDITOR_VAULT_KEY_OPTION_PREFIX: &str = "saved-connections-editor-vault-key-";
pub(super) const EDITOR_BROWSE_CERTIFICATE_ID: &str = "saved-connections-editor-browse-certificate";
pub(super) const EDITOR_AGENT_HINT_ID: &str = "saved-connections-editor-agent-hint";
pub(super) const EDITOR_INTERACTIVE_HINT_ID: &str = "saved-connections-editor-interactive-hint";
pub(super) const EDITOR_AGENT_FORWARD_ID: &str = "saved-connections-editor-agent-forward";
pub(super) const EDITOR_SUDO_AUTOFILL_ID: &str = "saved-connections-editor-sudo-autofill";
pub(super) const EDITOR_SUDO_PASSWORD_ID: &str = "saved-connections-editor-sudo-password";
pub(super) const EDITOR_SUDO_PASSWORD_CLEAR_ID: &str =
    "saved-connections-editor-sudo-password-clear";
pub(super) const EDITOR_SUDO_PASSWORD_BADGE_ID: &str =
    "saved-connections-editor-sudo-password-badge";
pub(super) const EDITOR_SUDO_HINT_ID: &str = "saved-connections-editor-sudo-hint";
pub(super) const EDITOR_KEEPALIVE_INTERVAL_ID: &str = "saved-connections-editor-keepalive-interval";
pub(super) const EDITOR_KEEPALIVE_COUNT_ID: &str = "saved-connections-editor-keepalive-count";
pub(super) const EDITOR_KEEPALIVE_DESC_ID: &str = "saved-connections-editor-keepalive-desc";
pub(super) const EDITOR_ENCODING_ID: &str = "saved-connections-editor-encoding";
pub(super) const EDITOR_ENCODING_DESC_ID: &str = "saved-connections-editor-encoding-desc";

/// The selector prefix of one encoding chip, so a test can pick a charset.
const ENCODING_OPTION_PREFIX: &str = "saved-connections-editor-encoding-";

/// The debug selector of the chip that selects `encoding`.
pub(super) fn encoding_option_id(encoding: &str) -> String {
    format!("{ENCODING_OPTION_PREFIX}{encoding}")
}

impl SavedConnectionsUi {
    /// Opens the blank form from the picker, keeping the picker beneath it.
    pub(super) fn open_new_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_editor(None, false, window, cx);
    }

    /// Opens the new-connection form filled with what the launcher parsed, or
    /// blank when the typed text is not a connection. Opening it saves and
    /// dials nothing; the user still has to press Save or connect.
    pub(super) fn open_new_editor_with_draft(
        &mut self,
        draft: Option<ProfileDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.start_editor(None, false, window, cx) {
            return;
        }
        let Some(draft) = draft else {
            return;
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.apply_draft(draft, window, cx);
        cx.notify();
    }

    /// Edits the row the picker currently has selected.
    pub(super) fn open_edit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected_id.clone() else {
            return;
        };
        self.open_edit_editor_for(id, window, cx);
    }

    /// Edits one exact saved id; stale row ids are ignored.
    pub(super) fn open_edit_editor_for(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.profiles.iter().any(|profile| profile.id == id) {
            return;
        }
        self.start_editor(Some(id), false, window, cx);
    }

    /// Opens the picker on one saved id and loads its edit form.
    ///
    /// The groups page knows the id but the picker may have never read its
    /// list, so the request waits for the read instead of being dropped. A
    /// picker that is already open and loaded edits the row at once.
    pub(crate) fn open_edit_profile_by_id(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            self.open(window, cx);
            self.edit_after_load = Some(id);
            return;
        }
        if self.profiles.iter().any(|profile| profile.id == id) {
            self.open_edit_editor_for(id, window, cx);
            return;
        }
        self.edit_after_load = Some(id);
        if !self.loading {
            self.load(window, cx);
        }
    }

    /// Keep the originating tab even if the user changes the active pane before Save.
    pub(super) fn open_tab_form(
        &mut self,
        tab: usize,
        record: &tterm_core::workspace::tab::Tab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = record
            .connection
            .as_ref()
            .and_then(|value| value.profile_id.clone())
            .filter(|id| !id.is_empty());
        let creating = id.is_none();
        if self.start_editor(id, false, window, cx)
            && let Some(editor) = self.editor.as_mut()
        {
            editor.source_tab = Some(tab);
            if creating {
                editor.apply_draft(super::profile::tab_draft(record), window, cx);
            }
        }
    }

    /// Creates the form and reports whether it did. A closed, still opening
    /// or saving picker returns `false`, so a caller adding a draft never
    /// writes into a form it did not just create.
    fn start_editor(
        &mut self,
        id: Option<String>,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open || self.opening || self.editor_saving() {
            return false;
        }
        self.group_admin.reset();
        let placeholders = state::EditorPlaceholders {
            name: self.text(cx, keys::CONNECTION_TITLE),
            host: self.text(cx, keys::CONNECTION_HOST_PLACEHOLDER),
            username: self.text(cx, keys::CONNECTION_USERNAME_PLACEHOLDER),
            group_path: self.text(cx, keys::CONNECTION_GROUP_PLACEHOLDER),
            password: self.text(cx, keys::CONNECTION_PASSWORD),
            saved_password: self.text(cx, keys::CONNECTION_SAVED_PASSWORD_PLACEHOLDER),
            passphrase: self.text(cx, keys::CONNECTION_PASSPHRASE_PLACEHOLDER),
            sudo_password: self.text(cx, keys::CONNECTION_SUDO_PASSWORD_PLACEHOLDER),
            saved_sudo_password: self.text(cx, keys::CONNECTION_SUDO_PASSWORD_SAVED_PLACEHOLDER),
            sudo_password_fallback: self.text(
                cx,
                keys::connection::CONNECTION_SUDO_PASSWORD_LOGIN_FALLBACK_PLACEHOLDER,
            ),
            login_script: self.text(cx, keys::CONNECTION_LOGIN_SCRIPT_PLACEHOLDER),
            serial_port: self.text(cx, keys::serial::PORT_PLACEHOLDER),
        };
        let editing = id.is_some();
        let mut editor = Editor::new(id.clone(), placeholders, window, cx);
        editor.duplicate = duplicate;
        editor.loading = editing;
        self.editor = Some(editor);
        self.editor_generation = self.editor_generation.wrapping_add(1);
        let generation = self.editor_generation;
        // A load must not leave the keyboard in an empty field that is about
        // to be replaced. The newly loaded form focuses the name field.
        if editing {
            self.focus_handle.focus(window, cx);
        }
        cx.notify();
        self.start_editor_proxies(generation, window, cx);
        self.start_editor_vault_keys(generation, window, cx);
        let Some(id) = id else {
            self.start_editor_mcp_access(generation, window, cx);
            return true;
        };
        #[cfg(test)]
        if let Some(result) = self.injected_editor_load.clone() {
            self.finish_editor_load(generation, &id, result, window, cx);
            return true;
        }
        let services = Arc::clone(&self.services);
        cx.spawn_in(window, async move |this, cx| {
            let result = super::profile::load(services.as_ref(), id.clone()).await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_load(generation, &id, result, window, cx);
                });
            });
        })
        .detach();
        true
    }

    fn finish_editor_load(
        &mut self,
        generation: u64,
        id: &str,
        result: Result<ProfileDraft, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let duplicate = {
            let Some(editor) = self.editor.as_ref() else {
                return;
            };
            if editor.id.as_deref() != Some(id) {
                return;
            }
            editor.duplicate
        };
        match result {
            Ok(draft) => {
                let serial = draft.kind == ProfileKind::Serial;
                if duplicate {
                    self.apply_duplicate_draft(draft, window, cx);
                } else if let Some(editor) = self.editor.as_mut() {
                    editor.error = None;
                    editor.apply_draft(draft, window, cx);
                }
                if serial {
                    self.load_editor_serial_ports(window, cx);
                } else {
                    self.start_editor_mcp_access(generation, window, cx);
                }
            }
            Err(message) => {
                let Some(editor) = self.editor.as_mut() else {
                    return;
                };
                eprintln!(
                    "tterm-gpui: failed to load a saved SSH connection for editing: {message}"
                );
                editor.loading = false;
                editor.load_failed = true;
                editor.error = Some(message);
                self.focus_handle.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Returns to the list without writing anything, keeping its selection.
    pub(super) fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_saving() || self.editor.is_none() {
            return;
        }
        self.editor = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// Switches the sign-in method without collecting a secret; the fields
    /// each method owns keep what the user typed.
    pub(super) fn set_editor_auth(
        &mut self,
        auth: AuthKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.auth = auth;
        // The sudo hint names the login password only for a password login.
        editor.refresh_sudo_password_placeholder(window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Typing a new sudo password unmarks a pending removal, as the reference
    /// form does: the clear button only removes the stored one.
    fn editor_sudo_password_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !editor.clear_sudo_password || editor.saving {
            return;
        }
        if editor.sudo_password.read(cx).value().is_empty() {
            return;
        }
        editor.clear_sudo_password = false;
        editor.refresh_sudo_password_placeholder(window, cx);
        cx.notify();
    }

    /// Turns keeping the typed password in the vault on or off.
    pub(super) fn set_editor_remember_password(&mut self, remember: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.remember_password = remember;
        editor.error = None;
        cx.notify();
    }

    /// Forwards the local SSH agent to the target host.
    pub(super) fn set_editor_agent_forward(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.agent_forward = forward;
        editor.error = None;
        cx.notify();
    }

    /// Offers the saved sudo password at the host's sudo prompts.
    pub(super) fn set_editor_sudo_autofill(&mut self, autofill: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.sudo_autofill = autofill;
        editor.error = None;
        cx.notify();
    }

    /// Marks the vault's sudo password for removal, or keeps it after all.
    pub(super) fn set_editor_clear_sudo_password(
        &mut self,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.clear_sudo_password = clear;
        if clear {
            editor
                .sudo_password
                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
        editor.refresh_sudo_password_placeholder(window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Selects one of the offered charsets.
    pub(super) fn set_editor_encoding(&mut self, encoding: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.encoding = normalize_encoding(&encoding);
        editor.error = None;
        cx.notify();
    }

    /// Opens the native picker for the private key or its certificate.
    pub(super) fn browse_editor_path(
        &mut self,
        field: EditorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.editor_saving() {
            return;
        }
        let title = match field {
            EditorField::CertificatePath => self.text(cx, keys::SSH_CERTIFICATE_PATH),
            _ => self.text(cx, keys::CONNECTION_PRIVATE_KEY_PATH),
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.picking.is_some() {
            return;
        }
        editor.picking = Some(field);
        let generation = self.editor_generation;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = paths
                .await
                .map_err(|_| "The native picker closed unexpectedly".to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
                .map(|paths| {
                    paths.and_then(|mut paths| (!paths.is_empty()).then(|| paths.remove(0)))
                });
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_browse(generation, field, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_editor_browse(
        &mut self,
        generation: u64,
        field: EditorField,
        result: Result<Option<PathBuf>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.picking = None;
        match result {
            Ok(Some(path)) => {
                let path = path.to_string_lossy().to_string();
                editor
                    .field_input(field)
                    .update(cx, |state, cx| state.set_value(path, window, cx));
                editor.error = None;
            }
            Ok(None) => {}
            Err(message) => editor.error = Some(message),
        }
        cx.notify();
    }

    /// Validates the visible fields once and saves through the profile model.
    pub(super) fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_editor_with(false, window, cx);
    }

    /// Saves a new profile and opens it in a new tab once it is stored.
    pub(super) fn submit_editor_and_connect(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.submit_editor_with(true, window, cx);
    }

    fn submit_editor_with(
        &mut self,
        connect_after_save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        let source = editor.source_tab;
        let values = editor.values(cx);
        if let Some(field) = invalid_field(&values) {
            let message = self.editor_field_message(cx, field);
            self.fail_editor_field(field, message, window, cx);
            return;
        }
        // The draft goes through the same rules the profile service applies,
        // so a chain or option this form does not show still cannot be saved
        // broken, and its own field takes the focus.
        let draft = {
            let Some(editor) = self.editor.as_ref() else {
                return;
            };
            build_draft(editor.id.clone(), values)
        };
        if let Err(error) = super::profile::validate_draft(&draft) {
            self.fail_editor_error(error, window, cx);
            return;
        }
        let generation = self.editor_generation;
        if let Some(editor) = self.editor.as_mut() {
            editor.saving = true;
            editor.connect_after_save = connect_after_save;
            editor.error = None;
            // A test still dialling the draft this save replaces must not
            // paint its answer into the list that follows.
            editor.connection_test.reset();
        }
        #[cfg(test)]
        {
            self.submitted_editor_draft = Some(draft.clone());
        }
        cx.notify();
        #[cfg(test)]
        if let Some(result) = self.injected_editor_save.clone() {
            self.finish_editor_save(generation, result, window, cx);
            return;
        }
        let services = Arc::clone(&self.services);
        let workspace = self.workspace.clone();
        let typed_tab = source.and_then(|id| {
            workspace
                .upgrade()?
                .read(cx)
                .tabs
                .get(id)?
                .binding
                .as_ref()
                .map(|b| b.tab_id().to_owned())
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = super::profile::save(services.as_ref(), draft, typed_tab).await;
            let result = saved
                .as_ref()
                .map(|profile| profile.id.clone())
                .map_err(Clone::clone);
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_save(generation, result, window, cx);
                });
                if let Ok(profile) = saved {
                    let _ = workspace.update(app, |workspace, cx| {
                        workspace.apply_saved_profile(
                            &profile,
                            source,
                            connect_after_save,
                            window,
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
    }

    /// Fills the group path from one of the existing groups offered below it.
    pub(super) fn set_editor_group_path(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor
            .group_path
            .update(cx, |state, cx| state.set_value(path, window, cx));
        editor.error = None;
        cx.notify();
    }

    /// Shows a field's message and puts the keyboard in that field.
    fn fail_editor_field(
        &mut self,
        field: EditorField,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor.as_mut() {
            editor.error = Some(message);
            editor.focus(field, window, cx);
        }
        cx.notify();
    }

    /// Translates a label that quotes the numbers the fields hold.
    fn text_with(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(arguments))
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a saved-connections label: {error}");
                key.as_str().to_string()
            })
    }

    /// The message the editor shows beside one of its fields.
    fn editor_field_message(&self, cx: &App, field: EditorField) -> String {
        let key: TranslationKey = match field {
            // A group path needs no validation; the shared resolver trims it
            // and treats an empty one as ungrouped. A blank name falls back to
            // the endpoint, so both read like a missing host.
            EditorField::Group | EditorField::Name | EditorField::Host => {
                keys::SAVED_CONNECTIONS_HOST_REQUIRED
            }
            EditorField::Username => keys::SAVED_CONNECTIONS_USERNAME_REQUIRED,
            EditorField::Port => keys::SAVED_CONNECTIONS_PORT_INVALID,
            EditorField::KeyPath => keys::SAVED_CONNECTIONS_KEY_PATH_REQUIRED,
            EditorField::CertificatePath => keys::SAVED_CONNECTIONS_CERTIFICATE_PATH_INVALID,
            // The remaining fields never fail on their own; the model reports
            // them through the draft rules instead.
            EditorField::Password
            | EditorField::KeyPassphrase
            | EditorField::SudoPassword
            | EditorField::KeepaliveInterval
            | EditorField::KeepaliveCount
            | EditorField::SerialPort
            | EditorField::SerialBaudRate => keys::SAVED_CONNECTIONS_HOST_REQUIRED,
        };
        self.text(cx, key)
    }

    fn finish_editor_save(
        &mut self,
        generation: u64,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.saving = false;
        match result {
            Ok(id) => {
                let connect_after_save = editor.connect_after_save;
                let from_tab = editor.source_tab.is_some();
                let group_path = editor.group_path.read(cx).value().to_string();
                let mcp_update = editor
                    .mcp_access
                    .pending_update(editor.kind, &id, &group_path);
                let group_notice = if group_path_changed(&group_path, &editor.loaded_group_path) {
                    editor.mcp_access.group_notice_target(&group_path)
                } else {
                    None
                };
                self.editor = None;
                self.editor_generation = self.editor_generation.wrapping_add(1);
                self.error = None;
                if let Some(update) = mcp_update {
                    self.persist_editor_mcp_access(update, window, cx);
                }
                if let Some((group_id, groups)) = group_notice {
                    self.announce_inherited_group_mcp(group_id, groups, cx);
                }
                if connect_after_save && from_tab {
                    self.close(window, cx);
                } else if connect_after_save {
                    self.open_profile_in_tab(id, true, window, cx);
                } else {
                    self.loading = true;
                    self.select_after_load = Some(id);
                    self.focus_handle.focus(window, cx);
                    cx.notify();
                    self.load(window, cx);
                }
            }
            Err(message) => {
                eprintln!("tterm-gpui: failed to save a saved SSH connection: {message}");
                editor.error = Some(message);
                editor.focus(EditorField::Name, window, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn editor_saving(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.saving)
    }
}
