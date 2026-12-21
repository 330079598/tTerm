//! The saved-passwords list's reveal, search, selection and delete actions.

use gpui_kit::Context;
use tterm_core::i18n::keys::security;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;

use super::super::SecuritySetting;
use super::super::actions;
use super::super::saved_secrets_view::kind_key;
use super::super::state::{
    PendingVerifiedAction, SecurityConfirmKind, VaultAction, reveal_timer_is_current,
};

impl SecuritySetting {
    /// Shows or hides one saved password. Asking again while it is shown
    /// hides it without another verification.
    pub fn toggle_reveal(&mut self, entry: SavedSecretEntry, cx: &mut Context<Self>) {
        if self.state.revealed_secret_key.as_deref() == Some(entry.key.as_str()) {
            self.hide_revealed_secret(cx);
            return;
        }
        self.reveal_key(entry.key, cx);
    }

    pub(super) fn reveal_key(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::RevealSecret) {
            return;
        }
        self.reveal_generation = self.reveal_generation.wrapping_add(1);
        self.state.revealed_secret_key = None;
        self.state.revealed_password = None;
        self.state.reveal_error = None;
        let shown = key.clone();
        let handle = self
            .runtime()
            .spawn(actions::reveal_saved_secret(self.secrets(), key));
        self.spawn(cx, handle, move |this, result, cx| {
            this.state.busy_action = None;
            match result {
                Ok(password) => {
                    this.state.revealed_secret_key = Some(shown);
                    this.state.revealed_password = Some(password);
                    this.state.reveal_error = None;
                    this.start_reveal_timer(cx);
                }
                Err(error) => {
                    let action = PendingVerifiedAction::RevealSecret(shown);
                    if this.handle_verification_required(&error, action, cx) {
                        return;
                    }
                    this.state.reveal_error = Some(if this.state.status.unlocked {
                        error
                    } else {
                        this.text(cx, security::REVEAL_SAVED_SECRET_FAILED)
                    });
                }
            }
        });
    }

    /// Starts the timer that hides the password once it has been visible long
    /// enough. The reveal counter makes a superseded timer harmless.
    pub(crate) fn start_reveal_timer(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        let reveal_generation = self.reveal_generation;
        let timeout = self.reveal_timeout;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(timeout).await;
            let _ = this.update(cx, |this, cx| {
                if !reveal_timer_is_current(
                    this.open,
                    this.generation,
                    generation,
                    this.reveal_generation,
                    reveal_generation,
                ) {
                    return;
                }
                this.state.revealed_secret_key = None;
                this.state.revealed_password = None;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn hide_revealed_secret(&mut self, cx: &mut Context<Self>) {
        self.reveal_generation = self.reveal_generation.wrapping_add(1);
        self.state.revealed_secret_key = None;
        self.state.revealed_password = None;
        self.state.reveal_error = None;
        cx.notify();
    }

    /// Mirrors the search field into the model, which filters the list.
    pub fn set_saved_secrets_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.state.saved_secrets_query = query;
        cx.notify();
    }

    pub fn toggle_saved_secret(&mut self, key: String, cx: &mut Context<Self>) {
        self.state.toggle_saved_secret_selection(&key);
        cx.notify();
    }

    pub fn select_all_filtered_saved_secrets(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = {
            let page: &Self = self;
            page.state
                .filtered_saved_secrets_matching(|kind| page.text(cx, kind_key(kind)))
                .into_iter()
                .map(|entry| entry.key.clone())
                .collect()
        };
        self.state.select_all_saved_secret_keys(&keys);
        cx.notify();
    }

    /// Clears the selected saved passwords, so a filter with no matches can
    /// drop a selection made before the search changed.
    pub fn clear_saved_secret_selection(&mut self, cx: &mut Context<Self>) {
        self.state.selected_saved_secret_keys.clear();
        cx.notify();
    }

    /// Asks for confirmation before deleting a saved password.
    pub fn request_delete_secret(&mut self, entry: SavedSecretEntry, cx: &mut Context<Self>) {
        self.state.confirm = Some(SecurityConfirmKind::DeleteSavedSecret {
            key: entry.key,
            label: entry.label,
        });
        cx.notify();
    }

    /// Asks for confirmation before deleting every selected saved password.
    pub fn request_delete_selected_saved_secrets(&mut self, cx: &mut Context<Self>) {
        let selected = self.state.selected_saved_secret_keys.clone();
        if selected.is_empty() {
            return;
        }
        if selected.len() == 1
            && let Some(entry) = self
                .state
                .saved_secrets
                .iter()
                .find(|entry| entry.key == selected[0])
        {
            self.state.confirm = Some(SecurityConfirmKind::DeleteSavedSecret {
                key: entry.key.clone(),
                label: entry.label.clone(),
            });
            cx.notify();
            return;
        }
        self.state.confirm = Some(SecurityConfirmKind::DeleteSavedSecrets { keys: selected });
        cx.notify();
    }

    pub(super) fn delete_secret(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.begin(VaultAction::DeleteSecret) {
            return;
        }
        let deleting = key.clone();
        let shown = self
            .state
            .saved_secrets
            .iter()
            .find(|entry| entry.key == key)
            .cloned();
        let handle = self
            .runtime()
            .spawn(actions::delete_saved_secret(self.secrets(), key));
        self.spawn(cx, handle, move |this, result, cx| {
            this.state.busy_action = None;
            match result {
                Ok(_) => {
                    this.state
                        .saved_secrets
                        .retain(|entry| entry.key != deleting);
                    this.state.prune_saved_secret_selection();
                    if this.state.revealed_secret_key.as_deref() == Some(deleting.as_str()) {
                        this.reveal_generation = this.reveal_generation.wrapping_add(1);
                        this.state.revealed_secret_key = None;
                        this.state.revealed_password = None;
                    }
                    this.state.error = None;
                    if let Some(entry) = shown {
                        let description = this.translated(
                            cx,
                            TranslationRequest::new(security::SAVED_SECRET_DELETED_DESCRIPTION)
                                .arguments(&[("label", ArgumentValue::Text(&entry.label))]),
                        );
                        this.show_notice(security::SAVED_SECRET_DELETED, Some(description), cx);
                    }
                }
                Err(error) => this.state.error = Some(error),
            }
        });
    }

    /// Deletes the selected saved passwords in one call and reports how many
    /// were removed.
    pub(super) fn delete_secrets(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        if keys.is_empty() {
            return;
        }
        if !self.begin(VaultAction::DeleteSecret) {
            return;
        }
        let deleting = keys.clone();
        let removed: Vec<SavedSecretEntry> = self
            .state
            .saved_secrets
            .iter()
            .filter(|entry| keys.contains(&entry.key))
            .cloned()
            .collect();
        let handle = self
            .runtime()
            .spawn(actions::delete_saved_secrets(self.secrets(), keys));
        self.spawn(cx, handle, move |this, result, cx| {
            this.state.busy_action = None;
            match result {
                Ok(deleted_count) => {
                    this.state
                        .saved_secrets
                        .retain(|entry| !deleting.contains(&entry.key));
                    this.state.prune_saved_secret_selection();
                    if this
                        .state
                        .revealed_secret_key
                        .as_deref()
                        .is_some_and(|key| deleting.iter().any(|deleted| deleted == key))
                    {
                        this.reveal_generation = this.reveal_generation.wrapping_add(1);
                        this.state.revealed_secret_key = None;
                        this.state.revealed_password = None;
                    }
                    this.state.error = None;
                    let description = if removed.len() == 1 {
                        this.translated(
                            cx,
                            TranslationRequest::new(security::SAVED_SECRET_DELETED_DESCRIPTION)
                                .arguments(&[("label", ArgumentValue::Text(&removed[0].label))]),
                        )
                    } else {
                        let count = if deleted_count > 0 {
                            deleted_count
                        } else {
                            removed.len()
                        };
                        this.translated(
                            cx,
                            TranslationRequest::new(security::SAVED_SECRETS_DELETED_DESCRIPTION)
                                .count(count as f64),
                        )
                    };
                    this.show_notice(security::SAVED_SECRET_DELETED, Some(description), cx);
                }
                Err(error) => this.state.error = Some(error),
            }
        });
    }
}
