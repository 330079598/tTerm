//! The key vault's import, rename, certificate, export and delete actions.
//!
//! The dialogs keep their own draft and submitting flags, so a key action
//! does not block a vault action running at the same time.

use gpui_kit::{ClipboardItem, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::ssh::key_vault::{
    ExportVaultKeyInput, RenameVaultKeyInput, SetVaultKeyCertificateInput, VaultKeyIdInput,
    VaultKeySummary,
};

use super::super::SecuritySetting;
use super::super::actions;
use super::super::state::{
    ImportKeyDraft, PendingVerifiedAction, RenameKeyDraft, SecurityConfirmKind,
};
use super::upsert_key;

impl SecuritySetting {
    /// Puts one key's public half on the clipboard, ready for
    /// `authorized_keys`.
    pub fn copy_public_key(&mut self, id: &str, cx: &mut Context<Self>) {
        self.state.notice = None;
        let Some(public_key) = self
            .state
            .vault_keys
            .iter()
            .find(|key| key.id == id)
            .map(|key| key.public_key.clone())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(public_key));
        let description = self.text(cx, keys::security::KEYS_PUBLIC_KEY_COPIED_DESCRIPTION);
        self.show_notice(
            keys::security::KEYS_PUBLIC_KEY_COPIED,
            Some(description),
            cx,
        );
        cx.notify();
    }

    /// Opens the import-key dialog with empty fields.
    pub fn open_import_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_dialog_fields(window, cx);
        self.state.import_key = Some(ImportKeyDraft::default());
        cx.notify();
    }

    pub fn close_import_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .state
            .import_key
            .as_ref()
            .is_some_and(|draft| draft.submitting)
        {
            return;
        }
        self.state.import_key = None;
        self.clear_dialog_fields(window, cx);
        cx.notify();
    }

    /// Validates the import draft and copies the key into the vault.
    pub fn submit_import_key(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.state.import_key.clone() else {
            return;
        };
        if draft.submitting {
            return;
        }
        let submission = match draft.build_submission() {
            Ok(submission) => submission,
            Err(error) => {
                if let Some(draft) = self.state.import_key.as_mut() {
                    draft.error = Some(error.message().to_string());
                }
                cx.notify();
                return;
            }
        };
        if let Some(draft) = self.state.import_key.as_mut() {
            draft.submitting = true;
            draft.error = None;
        }
        let handle = self
            .runtime()
            .spawn(actions::import_vault_key(self.secrets(), submission));
        self.spawn(cx, handle, |this, result, _cx| match result {
            Ok(key) => {
                this.state.import_key = None;
                upsert_key(&mut this.state.vault_keys, key);
                this.state.vault_keys_error = None;
            }
            Err(error) => {
                if let Some(draft) = this.state.import_key.as_mut() {
                    draft.submitting = false;
                    draft.error = Some(error);
                }
            }
        });
    }

    /// Opens the rename dialog with the key's current name filled in.
    pub fn open_rename_key(
        &mut self,
        id: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.rename_key = Some(RenameKeyDraft::for_key(id, name.clone()));
        self.set_input(|inputs| &inputs.rename_name, name, window, cx);
        cx.notify();
    }

    pub fn close_rename_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .state
            .rename_key
            .as_ref()
            .is_some_and(|draft| draft.submitting)
        {
            return;
        }
        self.state.rename_key = None;
        self.clear_dialog_fields(window, cx);
        cx.notify();
    }

    pub fn submit_rename_key(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.state.rename_key.clone() else {
            return;
        };
        if draft.submitting {
            return;
        }
        let name = match draft.checked_name() {
            Ok(name) => name,
            Err(error) => {
                if let Some(draft) = self.state.rename_key.as_mut() {
                    draft.error = Some(error.message().to_string());
                }
                cx.notify();
                return;
            }
        };
        if let Some(draft) = self.state.rename_key.as_mut() {
            draft.submitting = true;
            draft.error = None;
        }
        let handle = self.runtime().spawn(actions::rename_vault_key(
            self.secrets(),
            RenameVaultKeyInput { id: draft.id, name },
        ));
        self.spawn(cx, handle, |this, result, _cx| match result {
            Ok(key) => {
                this.state.rename_key = None;
                upsert_key(&mut this.state.vault_keys, key);
                this.state.vault_keys_error = None;
            }
            Err(error) => {
                if let Some(draft) = this.state.rename_key.as_mut() {
                    draft.submitting = false;
                    draft.error = Some(error);
                }
            }
        });
    }

    /// Sets, replaces or removes one key's certificate.
    pub fn set_key_certificate(
        &mut self,
        id: String,
        certificate_path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.state.notice = None;
        let removing = certificate_path.is_none();
        let handle = self.runtime().spawn(actions::set_vault_key_certificate(
            self.secrets(),
            SetVaultKeyCertificateInput {
                id,
                certificate_path,
            },
        ));
        self.spawn(cx, handle, move |this, result, cx| match result {
            Ok(key) => {
                upsert_key(&mut this.state.vault_keys, key);
                this.state.vault_keys_error = None;
                let title = if removing {
                    keys::security::KEYS_CERTIFICATE_REMOVED
                } else {
                    keys::security::KEYS_CERTIFICATE_UPDATED
                };
                this.show_notice(title, None, cx);
            }
            Err(error) => this.state.vault_keys_error = Some(error),
        });
    }

    /// Asks for confirmation before deleting a key from the vault.
    pub fn request_delete_key(&mut self, key: VaultKeySummary, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::DeleteVaultKey {
            id: key.id,
            name: key.name,
            used_by: key.used_by,
        });
        cx.notify();
    }

    pub(super) fn delete_key(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        self.state.notice = None;
        let deleting = id.clone();
        let handle = self.runtime().spawn(actions::delete_vault_key(
            self.secrets(),
            VaultKeyIdInput { id },
        ));
        self.spawn(cx, handle, move |this, result, cx| match result {
            Ok(_) => {
                this.state.vault_keys.retain(|key| key.id != deleting);
                this.state.vault_keys_error = None;
                this.show_notice(keys::security::KEYS_DELETED, Some(name), cx);
            }
            Err(error) => this.state.vault_keys_error = Some(error),
        });
    }

    /// Writes one key back to key files, asking for verification when the
    /// core requires it.
    pub fn export_key(
        &mut self,
        id: String,
        path: String,
        has_certificate: bool,
        cx: &mut Context<Self>,
    ) {
        self.state.notice = None;
        let input = ExportVaultKeyInput {
            id: id.clone(),
            path: path.clone(),
        };
        let handle = self
            .runtime()
            .spawn(actions::export_vault_key(self.secrets(), input));
        self.spawn(cx, handle, move |this, result, cx| match result {
            Ok(()) => {
                this.state.vault_keys_error = None;
                let key = if has_certificate {
                    keys::security::KEYS_EXPORTED_WITH_CERTIFICATE_DESCRIPTION
                } else {
                    keys::security::KEYS_EXPORTED_DESCRIPTION
                };
                let description = this.translated(
                    cx,
                    TranslationRequest::new(key).arguments(&[("path", ArgumentValue::Text(&path))]),
                );
                this.show_notice(keys::security::KEYS_EXPORTED, Some(description), cx);
            }
            Err(error) => {
                let action = PendingVerifiedAction::ExportVaultKey {
                    id,
                    path,
                    has_certificate,
                };
                if !this.handle_verification_required(&error, action, cx) {
                    this.state.vault_keys_error = Some(error);
                }
            }
        });
    }
}
