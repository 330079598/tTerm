//! The saved SSH connection editor's private-key vault picker.
//!
//! A key field names either a key file on this device or a key kept in the key
//! vault. The editor reads the vault once when it opens and remembers whether
//! the field shows a file or the vault, so a field filled with a
//! `tterm-key:` reference opens on the vault even before the list arrives. Only the
//! list and a newly imported summary are kept here; the key itself never
//! leaves the backend.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::{App, Context, Entity, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::services::AppServices;
use tterm_core::ssh::key_vault::{
    ImportVaultKeyInput, VaultKeySummary, import_vault_key_service, is_vault_key_path,
    key_reference, list_vault_keys_service, reference_id,
};

use super::super::SavedConnectionsUi;
use super::state::Editor;
#[cfg(test)]
use super::{EDITOR_VAULT_KEY_HINT_ID, EDITOR_VAULT_KEY_OPTION_PREFIX};

mod view;

#[cfg(test)]
use super::jump_hosts::jump_host_field_id;

/// Which of a key field's two sources is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeySource {
    /// A private key file on this device.
    File,
    /// A key kept in the key vault.
    Vault,
}

impl KeySource {
    fn is_vault(self) -> bool {
        matches!(self, Self::Vault)
    }
}

/// The key field an import or its feedback belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum KeyVaultTarget {
    /// The connection's own private key.
    Main,
    /// One manual hop's private key.
    JumpHost(usize),
}

/// The answer the last "Save to vault" left under one key field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum VaultSaveFeedback {
    Success(String),
    Error(String),
}

impl VaultSaveFeedback {
    /// The text under the field.
    pub(super) fn text(&self) -> &str {
        match self {
            Self::Success(text) | Self::Error(text) => text,
        }
    }

    /// Whether the text is a warning rather than a confirmation.
    pub(super) fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }
}

/// The vault list and the imports one open editor owns.
#[derive(Default)]
pub(crate) struct VaultKeysEditorState {
    keys: Vec<VaultKeySummary>,
    loaded: bool,
    load_error: Option<String>,
    /// The key field whose import is running, so every save button waits.
    saving_target: Option<KeyVaultTarget>,
    main_feedback: Option<VaultSaveFeedback>,
    jump_feedback: HashMap<usize, VaultSaveFeedback>,
    /// Whether an empty field last showed the vault, as the reference form
    /// remembers its source.
    main_vault_chosen: bool,
    /// Marks the editor dirty when the key path is typed, so the save button
    /// turns on as soon as the field is no longer empty.
    main_key_path_observer: Option<Subscription>,
    #[cfg(test)]
    injected_list: Option<Result<Vec<VaultKeySummary>, String>>,
    #[cfg(test)]
    injected_import: Option<InjectedVaultImport>,
}

/// A test import that answers in place of the vault.
#[cfg(test)]
type InjectedVaultImport =
    Box<dyn Fn(ImportVaultKeyInput) -> Result<VaultKeySummary, String> + Send>;

impl VaultKeysEditorState {
    /// Redraws the editor whenever the main key path is edited.
    pub(super) fn watch_main_key_path(
        &mut self,
        key_path: &Entity<InputState>,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.main_key_path_observer = Some(cx.observe(key_path, |_, _, cx| cx.notify()));
    }

    /// Every key the picker offers, sorted by name.
    pub(super) fn keys(&self) -> &[VaultKeySummary] {
        &self.keys
    }

    /// Whether the vault list was read.
    pub(super) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The failure the last read ended with, if it failed.
    pub(super) fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// One key by its vault id.
    pub(super) fn key(&self, id: &str) -> Option<&VaultKeySummary> {
        self.keys.iter().find(|key| key.id == id)
    }

    /// Whether an empty key field last showed the vault.
    pub(super) fn main_vault_chosen(&self) -> bool {
        self.main_vault_chosen
    }

    /// Remembers the source of an empty main key field.
    pub(super) fn set_main_vault_chosen(&mut self, chosen: bool) {
        self.main_vault_chosen = chosen;
    }

    /// The feedback under one key field.
    pub(super) fn feedback(&self, target: KeyVaultTarget) -> Option<&VaultSaveFeedback> {
        match target {
            KeyVaultTarget::Main => self.main_feedback.as_ref(),
            KeyVaultTarget::JumpHost(index) => self.jump_feedback.get(&index),
        }
    }

    /// The key field whose import is running, if any.
    pub(super) fn saving_target(&self) -> Option<KeyVaultTarget> {
        self.saving_target
    }

    /// Marks one key field's import as running.
    pub(super) fn begin_save(&mut self, target: KeyVaultTarget) {
        self.saving_target = Some(target);
        self.set_feedback(target, None);
    }

    /// Clears the running import once its answer is in.
    pub(super) fn finish_save(&mut self) {
        self.saving_target = None;
    }

    /// Stores or clears one key field's feedback.
    pub(super) fn set_feedback(
        &mut self,
        target: KeyVaultTarget,
        feedback: Option<VaultSaveFeedback>,
    ) {
        match target {
            KeyVaultTarget::Main => self.main_feedback = feedback,
            KeyVaultTarget::JumpHost(index) => match feedback {
                Some(feedback) => {
                    self.jump_feedback.insert(index, feedback);
                }
                None => {
                    self.jump_feedback.remove(&index);
                }
            },
        }
    }

    /// Clears the feedback under one hop.
    pub(super) fn clear_jump_feedback(&mut self, index: usize) {
        self.jump_feedback.remove(&index);
    }

    /// Drops hop feedback and any running hop import before the rows move.
    pub(super) fn clear_jump_targets(&mut self) {
        self.jump_feedback.clear();
        if matches!(self.saving_target, Some(KeyVaultTarget::JumpHost(_))) {
            self.saving_target = None;
        }
    }

    /// Resets the choices and answers when a loaded draft replaces the form.
    pub(super) fn reset_for_draft(&mut self) {
        self.main_vault_chosen = false;
        self.main_feedback = None;
        self.jump_feedback.clear();
        self.saving_target = None;
    }

    /// Applies one completed vault read.
    pub(super) fn finish_load(&mut self, result: Result<Vec<VaultKeySummary>, String>) {
        #[cfg(test)]
        let result = self.injected_list.clone().unwrap_or(result);
        match result {
            Ok(mut keys) => {
                sort_keys(&mut keys);
                self.keys = keys;
                self.loaded = true;
                self.load_error = None;
            }
            Err(message) => {
                eprintln!("tterm-gpui: failed to read the key vault: {message}");
                self.keys.clear();
                self.loaded = false;
                self.load_error = Some(message);
            }
        }
    }

    /// Adds a newly imported key, or replaces the one with the same id.
    pub(super) fn upsert_key(&mut self, summary: VaultKeySummary) {
        #[cfg(test)]
        if let Some(Ok(keys)) = self.injected_list.as_mut() {
            match keys.iter_mut().find(|key| key.id == summary.id) {
                Some(existing) => *existing = summary.clone(),
                None => keys.push(summary.clone()),
            }
            sort_keys(keys);
        }
        match self.keys.iter_mut().find(|key| key.id == summary.id) {
            Some(existing) => *existing = summary,
            None => self.keys.push(summary),
        }
        sort_keys(&mut self.keys);
        self.loaded = true;
        self.load_error = None;
    }
}

/// The vault list in the order the picker shows it.
fn sort_keys(keys: &mut [VaultKeySummary]) {
    keys.sort_by_key(|key| key.name.to_lowercase());
}

/// Reads the vault list for the open editor.
pub(super) async fn load_editor_vault_keys(
    services: &AppServices,
) -> Result<Vec<VaultKeySummary>, String> {
    services
        .shared
        .runtime
        .spawn(list_vault_keys_service(services.shared.secrets.clone()))
        .await
        .map_err(|error| format!("Failed to read the key vault: {error}"))?
}

/// Copies one key file into the vault.
async fn import_editor_vault_key(
    services: &AppServices,
    input: ImportVaultKeyInput,
) -> Result<VaultKeySummary, String> {
    services
        .shared
        .runtime
        .spawn(import_vault_key_service(
            services.shared.secrets.clone(),
            input,
        ))
        .await
        .map_err(|error| format!("Failed to save the key to the vault: {error}"))?
}

impl Editor {
    /// Whether the connection's key field shows a file or the vault.
    pub(super) fn main_key_source(&self, cx: &App) -> KeySource {
        let value = self.key_path.read(cx).value();
        if is_vault_key_path(&value) || self.vault_keys.main_vault_chosen() {
            KeySource::Vault
        } else {
            KeySource::File
        }
    }
}

impl SavedConnectionsUi {
    /// Starts the one read that fills the vault key options, ignoring a read
    /// that finishes after the editor was replaced.
    pub(super) fn start_editor_vault_keys(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        if let Some(result) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.vault_keys.injected_list.clone())
        {
            self.finish_editor_vault_keys_load(generation, result, cx);
            return;
        }
        let services = Arc::clone(&self.services);
        cx.spawn_in(window, async move |this, cx| {
            let result = load_editor_vault_keys(services.as_ref()).await;
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_vault_keys_load(generation, result, cx);
                });
            });
        })
        .detach();
    }

    fn finish_editor_vault_keys_load(
        &mut self,
        generation: u64,
        result: Result<Vec<VaultKeySummary>, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.vault_keys.finish_load(result);
        cx.notify();
    }

    /// Chooses the key file or the vault for one field, clearing its value.
    pub(super) fn set_editor_key_source(
        &mut self,
        target: KeyVaultTarget,
        next: KeySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.editor_key_source(target, cx) else {
            return;
        };
        if current == next {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        match target {
            KeyVaultTarget::Main => {
                editor.vault_keys.set_main_vault_chosen(next.is_vault());
                editor
                    .key_path
                    .update(cx, |state, cx| state.set_value(String::new(), window, cx));
                editor.vault_keys.set_feedback(target, None);
            }
            KeyVaultTarget::JumpHost(index) => {
                if editor.jump_hosts.vault_chosen(index).is_none() {
                    return;
                }
                editor
                    .jump_hosts
                    .set_key_source(index, next.is_vault(), window, cx);
                editor.vault_keys.clear_jump_feedback(index);
            }
        }
        editor.error = None;
        cx.notify();
    }

    /// Points one key field at a key in the vault.
    pub(super) fn select_editor_vault_key(
        &mut self,
        target: KeyVaultTarget,
        key_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        let reference = key_reference(&key_id);
        match target {
            KeyVaultTarget::Main => {
                editor.vault_keys.set_main_vault_chosen(true);
                editor
                    .key_path
                    .update(cx, |state, cx| state.set_value(reference, window, cx));
                editor.vault_keys.set_feedback(target, None);
            }
            KeyVaultTarget::JumpHost(index) => {
                if editor.jump_hosts.vault_chosen(index).is_none() {
                    return;
                }
                editor
                    .jump_hosts
                    .set_vault_reference(index, reference, window, cx);
                editor.vault_keys.clear_jump_feedback(index);
            }
        }
        editor.error = None;
        cx.notify();
    }

    /// Copies one key file into the vault and points the field at the copy.
    pub(super) fn save_editor_key_to_vault(
        &mut self,
        target: KeyVaultTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        if editor.vault_keys.saving_target().is_some() {
            return;
        }
        let (path, passphrase) = match target {
            KeyVaultTarget::Main => (
                editor.key_path.read(cx).value().trim().to_string(),
                editor.key_passphrase.read(cx).value().to_string(),
            ),
            KeyVaultTarget::JumpHost(index) => match editor.jump_hosts.key_material(index, cx) {
                Some(material) => material,
                None => return,
            },
        };
        if path.is_empty() {
            return;
        }
        let input = ImportVaultKeyInput {
            path,
            name: None,
            passphrase: (!passphrase.is_empty()).then_some(passphrase),
            remember_passphrase: false,
            certificate_path: None,
        };
        let generation = self.editor_generation;
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.vault_keys.begin_save(target);
        editor.error = None;
        cx.notify();
        #[cfg(test)]
        {
            let injected = self.editor.as_ref().and_then(|editor| {
                editor
                    .vault_keys
                    .injected_import
                    .as_ref()
                    .map(|import| import(input.clone()))
            });
            if let Some(result) = injected {
                self.finish_editor_key_import(generation, target, result, window, cx);
                return;
            }
        }
        let services = Arc::clone(&self.services);
        cx.spawn_in(window, async move |this, cx| {
            let result = import_editor_vault_key(services.as_ref(), input).await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_editor_key_import(generation, target, result, window, cx);
                });
            });
        })
        .detach();
    }

    /// Applies one import's answer to the field that asked for it.
    fn finish_editor_key_import(
        &mut self,
        generation: u64,
        target: KeyVaultTarget,
        result: Result<VaultKeySummary, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let (feedback, imported) = match result {
            Ok(summary) => {
                let text = self.text_with(
                    cx,
                    keys::security::KEY_VAULT_FIELD_SAVED_TO_VAULT_DESC,
                    &[("name", ArgumentValue::Text(&summary.name))],
                );
                (VaultSaveFeedback::Success(text), Some(summary))
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to save a private key to the key vault: {error}");
                let failed = self.text(cx, keys::security::KEY_VAULT_FIELD_SAVE_TO_VAULT_FAILED);
                (VaultSaveFeedback::Error(format!("{failed}: {error}")), None)
            }
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.vault_keys.saving_target() != Some(target) {
            return;
        }
        editor.vault_keys.finish_save();
        if let Some(summary) = imported {
            let reference = key_reference(&summary.id);
            match target {
                KeyVaultTarget::Main => {
                    editor.vault_keys.set_main_vault_chosen(true);
                    editor
                        .key_path
                        .update(cx, |state, cx| state.set_value(reference, window, cx));
                }
                KeyVaultTarget::JumpHost(index) => {
                    editor
                        .jump_hosts
                        .set_vault_reference(index, reference, window, cx);
                }
            }
            editor.vault_keys.upsert_key(summary);
        }
        editor.vault_keys.set_feedback(target, Some(feedback));
        cx.notify();
    }

    /// Whether one key field shows a file or the vault, when it exists.
    fn editor_key_source(&self, target: KeyVaultTarget, cx: &App) -> Option<KeySource> {
        let editor = self.editor.as_ref()?;
        match target {
            KeyVaultTarget::Main => Some(editor.main_key_source(cx)),
            KeyVaultTarget::JumpHost(index) => {
                let value = editor.jump_hosts.key_path_value(index, cx)?;
                let chosen = editor.jump_hosts.vault_chosen(index)?;
                Some(if is_vault_key_path(&value) || chosen {
                    KeySource::Vault
                } else {
                    KeySource::File
                })
            }
        }
    }

    /// Opens the native picker for a key source's key file.
    fn browse_editor_key_path(
        &mut self,
        target: KeyVaultTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            KeyVaultTarget::Main => {
                self.browse_editor_path(super::state::EditorField::KeyPath, window, cx)
            }
            KeyVaultTarget::JumpHost(index) => self.browse_editor_jump_host_path(
                index,
                super::jump_hosts::state::JumpHostPathField::KeyPath,
                window,
                cx,
            ),
        }
    }
}

/// A hint under a vault key field.
struct VaultHint {
    text: String,
    destructive: bool,
}

/// The hint the reference form shows, in its exact priority order.
fn vault_hint(
    picker: &SavedConnectionsUi,
    cx: &App,
    vault: &VaultKeysEditorState,
    value: &str,
    feedback: Option<&VaultSaveFeedback>,
) -> Option<VaultHint> {
    if let Some(error) = vault.load_error() {
        let text = picker.text_with(
            cx,
            keys::security::KEY_VAULT_FIELD_UNREADABLE,
            &[("error", ArgumentValue::Text(error))],
        );
        return Some(VaultHint {
            text,
            destructive: true,
        });
    }
    if !vault.is_loaded() {
        return None;
    }
    if let Some(id) = reference_id(value) {
        match vault.key(id) {
            None => {
                return Some(VaultHint {
                    text: picker.text(cx, keys::security::KEY_VAULT_FIELD_MISSING),
                    destructive: true,
                });
            }
            Some(key) if key.passphrase_saved => {
                return Some(VaultHint {
                    text: picker.text(cx, keys::security::KEY_VAULT_FIELD_PASSPHRASE_SAVED),
                    destructive: false,
                });
            }
            Some(_) => {}
        }
    }
    if vault.keys().is_empty() {
        return Some(VaultHint {
            text: picker.text(cx, keys::security::KEY_VAULT_FIELD_NO_KEYS),
            destructive: false,
        });
    }
    feedback.map(|feedback| VaultHint {
        text: feedback.text().to_string(),
        destructive: feedback.is_error(),
    })
}

/// The selector of one vault key's option.
#[cfg(test)]
pub(super) fn vault_key_option_id(target: KeyVaultTarget, key_id: &str) -> String {
    match target {
        KeyVaultTarget::Main => format!("{EDITOR_VAULT_KEY_OPTION_PREFIX}{key_id}"),
        KeyVaultTarget::JumpHost(index) => {
            jump_host_field_id(index, &format!("vault-key-{key_id}"))
        }
    }
}

/// The selector of the unknown-key option.
#[cfg(test)]
pub(super) fn vault_unknown_option_id(target: KeyVaultTarget) -> String {
    vault_key_option_id(target, "unknown")
}

/// The selector of the hint under one key field.
#[cfg(test)]
pub(super) fn vault_hint_id(target: KeyVaultTarget) -> String {
    match target {
        KeyVaultTarget::Main => EDITOR_VAULT_KEY_HINT_ID.to_string(),
        KeyVaultTarget::JumpHost(index) => jump_host_field_id(index, "vault-key-hint"),
    }
}

#[cfg(test)]
impl SavedConnectionsUi {
    /// Fills the open editor's vault list without a database.
    pub(super) fn set_editor_vault_keys_for_test(
        &mut self,
        result: Result<Vec<VaultKeySummary>, String>,
        cx: &mut Context<Self>,
    ) {
        let generation = self.editor_generation;
        if let Some(editor) = self.editor.as_mut() {
            editor.vault_keys.injected_list = Some(result.clone());
        }
        self.finish_editor_vault_keys_load(generation, result, cx);
    }

    /// Substitutes the import the editor would send to the vault.
    pub(super) fn set_editor_vault_import_for_test(
        &mut self,
        import: impl Fn(ImportVaultKeyInput) -> Result<VaultKeySummary, String> + Send + 'static,
    ) {
        if let Some(editor) = self.editor.as_mut() {
            editor.vault_keys.injected_import = Some(Box::new(import));
        }
    }

    /// The source one key field currently shows.
    pub(super) fn editor_key_source_for_test(
        &self,
        target: KeyVaultTarget,
        cx: &App,
    ) -> Option<KeySource> {
        self.editor_key_source(target, cx)
    }

    /// The feedback under one key field.
    pub(super) fn editor_vault_feedback_for_test(
        &self,
        target: KeyVaultTarget,
    ) -> Option<VaultSaveFeedback> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.vault_keys.feedback(target).cloned())
    }

    /// The hint one vault key field would show, as text and whether it warns.
    pub(super) fn editor_vault_hint_for_test(
        &self,
        target: KeyVaultTarget,
        cx: &App,
    ) -> Option<(String, bool)> {
        let editor = self.editor.as_ref()?;
        let value = match target {
            KeyVaultTarget::Main => editor.key_path.read(cx).value().to_string(),
            KeyVaultTarget::JumpHost(index) => editor.jump_hosts.key_path_value(index, cx)?,
        };
        vault_hint(
            self,
            cx,
            &editor.vault_keys,
            &value,
            editor.vault_keys.feedback(target),
        )
        .map(|hint| (hint.text, hint.destructive))
    }

    /// The vault key ids the open editor offers.
    pub(super) fn editor_vault_key_ids_for_test(&self) -> Vec<String> {
        self.editor
            .as_ref()
            .map(|editor| {
                editor
                    .vault_keys
                    .keys()
                    .iter()
                    .map(|key| key.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}
