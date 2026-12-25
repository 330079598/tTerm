//! The page's text inputs and the actions that read them.
//!
//! Every field is a real [`InputState`] created when the page opens and
//! dropped when it closes, so a typed master password never outlives the
//! visit. The password fields are masked; the dialogs read their text only
//! when a button or Enter submits them, which keeps a half-typed value out of
//! the model.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;

use super::SecuritySetting;
use super::state::{ImportKeySource, UnlockPurpose};
use super::validation::{PasswordValidationError, validate_new_password, validate_password_change};

/// Picks one field out of [`SecurityInputs`].
type InputPick = fn(&SecurityInputs) -> &Entity<InputState>;

/// Every text field the page and its dialogs own.
pub(crate) struct SecurityInputs {
    pub(crate) unlock_password: Entity<InputState>,
    pub(crate) unlock_new_password: Entity<InputState>,
    pub(crate) unlock_confirm_password: Entity<InputState>,
    pub(crate) choose_password: Entity<InputState>,
    pub(crate) choose_confirm: Entity<InputState>,
    pub(crate) current_password: Entity<InputState>,
    pub(crate) new_password: Entity<InputState>,
    pub(crate) confirm_password: Entity<InputState>,
    pub(crate) verify_password: Entity<InputState>,
    pub(crate) known_hosts_query: Entity<InputState>,
    pub(crate) saved_secrets_query: Entity<InputState>,
    pub(crate) vault_keys_query: Entity<InputState>,
    pub(crate) import_name: Entity<InputState>,
    pub(crate) import_path: Entity<InputState>,
    pub(crate) import_pem: Entity<InputState>,
    pub(crate) import_passphrase: Entity<InputState>,
    pub(crate) import_certificate: Entity<InputState>,
    pub(crate) rename_name: Entity<InputState>,
    _changes: Vec<Subscription>,
}

impl SecurityInputs {
    /// Creates every input empty and refreshes the page whenever one changes,
    /// so a button that needs text enables as soon as it is typed.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<SecuritySetting>) -> Self {
        let unlock_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let unlock_new_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let unlock_confirm_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let choose_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let choose_confirm = cx.new(|cx| InputState::new(window, cx).masked(true));
        let current_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let new_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let confirm_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let verify_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let known_hosts_query = cx.new(|cx| InputState::new(window, cx));
        let saved_secrets_query = cx.new(|cx| InputState::new(window, cx));
        let vault_keys_query = cx.new(|cx| InputState::new(window, cx));
        let import_name = cx.new(|cx| InputState::new(window, cx));
        let import_path = cx.new(|cx| InputState::new(window, cx));
        let import_pem = cx.new(|cx| InputState::new(window, cx));
        let import_passphrase = cx.new(|cx| InputState::new(window, cx).masked(true));
        let import_certificate = cx.new(|cx| InputState::new(window, cx));
        let rename_name = cx.new(|cx| InputState::new(window, cx));
        let mut changes = Vec::new();
        for input in [
            &unlock_password,
            &unlock_new_password,
            &unlock_confirm_password,
            &choose_password,
            &choose_confirm,
            &current_password,
            &new_password,
            &confirm_password,
            &verify_password,
            &known_hosts_query,
            &saved_secrets_query,
            &vault_keys_query,
            &import_name,
            &import_path,
            &import_pem,
            &import_passphrase,
            &import_certificate,
            &rename_name,
        ] {
            changes.push(cx.subscribe_in(input, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.sync_search_queries(cx);
                    cx.notify();
                }
            }));
        }
        Self {
            unlock_password,
            unlock_new_password,
            unlock_confirm_password,
            choose_password,
            choose_confirm,
            current_password,
            new_password,
            confirm_password,
            verify_password,
            known_hosts_query,
            saved_secrets_query,
            vault_keys_query,
            import_name,
            import_path,
            import_pem,
            import_passphrase,
            import_certificate,
            rename_name,
            _changes: changes,
        }
    }
}

impl SecuritySetting {
    /// One field's text, or an empty string while the page holds no inputs.
    pub(crate) fn input_text(&self, cx: &App, pick: InputPick) -> String {
        self.inputs
            .as_ref()
            .map(|inputs| pick(inputs).read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// One field's entity, for building the widget that edits it.
    pub(crate) fn input(&self, pick: InputPick) -> Option<Entity<InputState>> {
        self.inputs.as_ref().map(|inputs| pick(inputs).clone())
    }

    pub(crate) fn set_input(
        &self,
        pick: InputPick,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self.input(pick) else {
            return;
        };
        input.update(cx, |input, cx| input.set_value(value, window, cx));
    }

    /// Fills the placeholders the fields show before anything is typed.
    pub(crate) fn set_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholders: [(InputPick, TranslationKey); 5] = [
            (
                |inputs| &inputs.known_hosts_query,
                keys::security::KNOWN_HOSTS_SEARCH_PLACEHOLDER,
            ),
            (
                |inputs| &inputs.saved_secrets_query,
                keys::security::SAVED_PASSWORDS_SEARCH_PLACEHOLDER,
            ),
            (
                |inputs| &inputs.vault_keys_query,
                keys::security::KEYS_SEARCH_PLACEHOLDER,
            ),
            (
                |inputs| &inputs.import_name,
                keys::security::IMPORT_KEY_NAME_PLACEHOLDER,
            ),
            (
                |inputs| &inputs.unlock_password,
                keys::security::MASTER_PASSWORD_PLACEHOLDER,
            ),
        ];
        for (pick, key) in placeholders {
            let text = self.text(cx, key);
            if let Some(input) = self.input(pick) {
                input.update(cx, |input, cx| input.set_placeholder(text, window, cx));
            }
        }
    }

    /// Mirrors the search field into the model, which filters the list.
    pub(crate) fn sync_known_hosts_query(&mut self, cx: &mut Context<Self>) {
        let query = self.input_text(cx, |inputs| &inputs.known_hosts_query);
        if self.state.known_hosts_query != query {
            self.state.known_hosts_query = query;
        }
    }

    /// Mirrors every list search field into the model, so one change handler
    /// keeps both new searches filtering alongside trusted hosts.
    pub(crate) fn sync_search_queries(&mut self, cx: &mut Context<Self>) {
        self.sync_known_hosts_query(cx);
        let query = self.input_text(cx, |inputs| &inputs.saved_secrets_query);
        if self.state.saved_secrets_query != query {
            self.state.saved_secrets_query = query;
        }
        let query = self.input_text(cx, |inputs| &inputs.vault_keys_query);
        if self.state.vault_keys_query != query {
            self.state.vault_keys_query = query;
        }
    }

    /// Empties every master-password field, so a submitted or abandoned one
    /// never stays in memory.
    pub(crate) fn clear_vault_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        let picks: [InputPick; 8] = [
            |inputs| &inputs.unlock_password,
            |inputs| &inputs.unlock_new_password,
            |inputs| &inputs.unlock_confirm_password,
            |inputs| &inputs.choose_password,
            |inputs| &inputs.choose_confirm,
            |inputs| &inputs.current_password,
            |inputs| &inputs.new_password,
            |inputs| &inputs.confirm_password,
        ];
        for pick in picks {
            self.set_input(pick, String::new(), window, cx);
        }
    }

    /// Empties the dialog fields, including the import passphrase.
    pub(crate) fn clear_dialog_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        let picks: [InputPick; 7] = [
            |inputs| &inputs.verify_password,
            |inputs| &inputs.import_name,
            |inputs| &inputs.import_path,
            |inputs| &inputs.import_pem,
            |inputs| &inputs.import_passphrase,
            |inputs| &inputs.import_certificate,
            |inputs| &inputs.rename_name,
        ];
        for pick in picks {
            self.set_input(pick, String::new(), window, cx);
        }
    }

    /// Copies the typed import fields into the draft the validation reads.
    pub(crate) fn fill_import_draft(&mut self, cx: &App) {
        let name = self.input_text(cx, |inputs| &inputs.import_name);
        let path = self.input_text(cx, |inputs| &inputs.import_path);
        let pem = self.input_text(cx, |inputs| &inputs.import_pem);
        let passphrase = self.input_text(cx, |inputs| &inputs.import_passphrase);
        let certificate = self.input_text(cx, |inputs| &inputs.import_certificate);
        let Some(draft) = self.state.import_key.as_mut() else {
            return;
        };
        draft.name = name;
        draft.private_key_path = path;
        draft.private_key_pem = pem;
        draft.passphrase = passphrase;
        draft.certificate_path = certificate;
    }

    /// Copies the typed rename name into its draft.
    pub(crate) fn fill_rename_draft(&mut self, cx: &App) {
        let name = self.input_text(cx, |inputs| &inputs.rename_name);
        if let Some(draft) = self.state.rename_key.as_mut() {
            draft.new_name = name;
        }
    }

    pub(crate) fn set_import_source(&mut self, source: ImportKeySource, cx: &mut Context<Self>) {
        if let Some(draft) = self.state.import_key.as_mut() {
            draft.source = source;
        }
        cx.notify();
    }

    pub(crate) fn set_import_remember(&mut self, remember: bool, cx: &mut Context<Self>) {
        if let Some(draft) = self.state.import_key.as_mut() {
            draft.remember_passphrase = remember;
        }
        cx.notify();
    }

    /// Submits the import dialog with the text typed into it.
    pub(crate) fn submit_typed_import(&mut self, cx: &mut Context<Self>) {
        self.fill_import_draft(cx);
        self.submit_import_key(cx);
    }

    /// Submits the rename dialog with the text typed into it.
    pub(crate) fn submit_typed_rename(&mut self, cx: &mut Context<Self>) {
        self.fill_rename_draft(cx);
        self.submit_rename_key(cx);
    }

    /// Verifies with the typed master password, which is cleared first.
    pub(crate) fn submit_typed_verification(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.input_text(cx, |inputs| &inputs.verify_password);
        if let Some(prompt) = self.state.verification.as_mut() {
            prompt.password = typed;
        }
        self.set_input(|inputs| &inputs.verify_password, String::new(), window, cx);
        self.submit_verification(cx);
    }

    /// Sets the first master password of password mode.
    pub(crate) fn submit_choose_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = self.input_text(cx, |inputs| &inputs.choose_password);
        let confirm = self.input_text(cx, |inputs| &inputs.choose_confirm);
        if let Err(error) = validate_new_password(&new, &confirm) {
            let message = self.password_error(error, cx);
            self.state.error = Some(message);
            cx.notify();
            return;
        }
        self.clear_vault_fields(window, cx);
        self.set_storage_mode("password", Some(new), cx);
    }

    /// Unlocks, migrates or sets the first master password, reading whichever
    /// fields the card currently shows.
    pub(crate) fn submit_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let setting_password = self.state.unlock_purpose() == Some(UnlockPurpose::SetPassword);
        let password = if setting_password {
            let new = self.input_text(cx, |inputs| &inputs.unlock_new_password);
            let confirm = self.input_text(cx, |inputs| &inputs.unlock_confirm_password);
            if let Err(error) = validate_new_password(&new, &confirm) {
                let message = self.password_error(error, cx);
                self.state.error = Some(message);
                cx.notify();
                return;
            }
            new
        } else {
            self.input_text(cx, |inputs| &inputs.unlock_password)
        };
        self.clear_vault_fields(window, cx);
        self.unlock(password, cx);
    }

    /// Changes the master password, or sets or replaces the recovery password.
    pub(crate) fn submit_master_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.input_text(cx, |inputs| &inputs.current_password);
        let new = self.input_text(cx, |inputs| &inputs.new_password);
        let confirm = self.input_text(cx, |inputs| &inputs.confirm_password);
        let changing = self.state.status.has_master_password;
        let validated = if changing {
            validate_password_change(&current, &new, &confirm)
        } else {
            validate_new_password(&new, &confirm)
        };
        if let Err(error) = validated {
            let message = self.password_error(error, cx);
            self.state.error = Some(message);
            cx.notify();
            return;
        }
        self.clear_vault_fields(window, cx);
        if changing {
            self.change_password(&current, &new, &confirm, cx);
        } else {
            self.set_master_password(&new, &confirm, cx);
        }
    }

    /// The message the card shows for a broken password rule.
    fn password_error(&self, error: PasswordValidationError, cx: &App) -> String {
        match error {
            PasswordValidationError::Mismatch => self.text(cx, keys::security::PASSWORD_MISMATCH),
            other => other.message().to_string(),
        }
    }
}
