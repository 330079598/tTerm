//! The saved SSH connection editor's actions and lifecycle.
//!
//! Opening, loading, saving, cancelling and every change the dialog's controls
//! make are here. The fields and draft rules live in [`state`], the two halves
//! of the dialog in [`view`] and [`auth_view`], the session choices in
//! [`session_view`] and the connection test in [`test_connection`].

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{App, Context, PathPromptOptions, Window};
#[cfg(test)]
use gpui_kit::{point, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};

use super::SavedConnectionsUi;
use super::profile::{AuthKind, DraftField, ProfileDraft};

mod auth_view;
mod duplicate;
mod jump_hosts;
#[cfg(test)]
mod jump_proxy_tests;
mod proxy;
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

use self::state::{Editor, EditorField, build_draft, invalid_field, normalize_encoding};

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
                if duplicate {
                    self.apply_duplicate_draft(draft, window, cx);
                } else if let Some(editor) = self.editor.as_mut() {
                    editor.error = None;
                    editor.apply_draft(draft, window, cx);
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
        cx.spawn_in(window, async move |this, cx| {
            let result = super::profile::save(services.as_ref(), draft).await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_save(generation, result, window, cx);
                });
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
            | EditorField::LoginScript => keys::SAVED_CONNECTIONS_HOST_REQUIRED,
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
                self.editor = None;
                self.editor_generation = self.editor_generation.wrapping_add(1);
                self.error = None;
                if connect_after_save {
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

    #[cfg(test)]
    pub(super) fn set_editor_load_for_test(&mut self, result: Result<ProfileDraft, String>) {
        self.injected_editor_load = Some(result);
    }

    #[cfg(test)]
    pub(super) fn set_editor_save_for_test(&mut self, result: Result<String, String>) {
        self.injected_editor_save = Some(result);
    }

    /// Answers the next saved-profile open instead of loading and dialling it.
    #[cfg(test)]
    pub(super) fn set_profile_open_for_test(&mut self, result: Result<(), String>) {
        self.injected_profile_open = Some(result);
    }

    /// The saved id the picker last asked the workspace to open.
    #[cfg(test)]
    pub(super) fn last_opened_profile_for_test(&self) -> Option<&str> {
        self.last_opened_profile.as_deref()
    }

    #[cfg(test)]
    pub(in crate::terminal_demo::window) fn editor_is_open(&self) -> bool {
        self.editor.is_some()
    }

    #[cfg(test)]
    pub(crate) fn editor_id_for_test(&self) -> Option<&str> {
        self.editor.as_ref().and_then(|editor| editor.id.as_deref())
    }

    /// Whether the open form is a copy that can only create a profile.
    #[cfg(test)]
    pub(super) fn editor_duplicate_for_test(&self) -> bool {
        self.editor.as_ref().is_some_and(|editor| editor.duplicate)
    }

    #[cfg(test)]
    pub(in crate::terminal_demo::window) fn editor_values_for_test(
        &self,
        cx: &App,
    ) -> Option<state::EditorValues> {
        self.editor.as_ref().map(|editor| editor.values(cx))
    }

    /// The draft Save would write, so a test can check what an edit keeps.
    #[cfg(test)]
    pub(super) fn editor_draft_for_test(&self, cx: &App) -> Option<ProfileDraft> {
        let editor = self.editor.as_ref()?;
        Some(build_draft(editor.id.clone(), editor.values(cx)))
    }

    #[cfg(test)]
    pub(super) fn focus_editor_field_for_test(
        &mut self,
        field: EditorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor.as_ref() {
            editor.focus(field, window, cx);
        }
    }

    #[cfg(test)]
    pub(in crate::terminal_demo::window) fn editor_name_focused_for_test(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            editor
                .name
                .read(cx)
                .presentation()
                .focus_handle()
                .is_focused(window)
        })
    }

    #[cfg(test)]
    pub(super) fn editor_error_for_test(&self) -> Option<&str> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.error.as_deref())
    }

    #[cfg(test)]
    pub(super) fn editor_clear_sudo_password_for_test(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.clear_sudo_password)
    }

    #[cfg(test)]
    pub(in crate::terminal_demo::window) fn submitted_editor_draft_for_test(
        &self,
    ) -> Option<&ProfileDraft> {
        self.submitted_editor_draft.as_ref()
    }

    /// Scrolls the body, so a test can reach the fields below the first screen.
    #[cfg(test)]
    pub(super) fn scroll_editor_body_for_test(&mut self, offset: f32, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        editor.body_scroll.set_offset(point(px(0.0), px(offset)));
        cx.notify();
    }
}

/// The field that shows a model validation error, when this form has one.
fn editor_field_for_draft_field(field: &DraftField) -> Option<EditorField> {
    match field {
        DraftField::Name => None,
        DraftField::Host => Some(EditorField::Host),
        DraftField::Port => Some(EditorField::Port),
        DraftField::Username => Some(EditorField::Username),
        DraftField::KeyPath => Some(EditorField::KeyPath),
        DraftField::CertificatePath => Some(EditorField::CertificatePath),
        DraftField::JumpHosts | DraftField::JumpHost { .. } => None,
    }
}
