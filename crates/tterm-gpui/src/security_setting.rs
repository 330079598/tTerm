//! The security settings page: saved passwords, the SSH key vault and known
//! hosts.
//!
//! The page is a native front end over the same core services the Tauri
//! commands use. Loading and every write run on the shared runtime, and the
//! model keeps the last error for each operation so the view can say what to
//! fix. The typed passwords and search fields live in [`inputs`], so closing
//! the page drops them together with the state that named them.

use std::sync::Arc;

use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Subscription, Window};
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::config_state::ConfigState;
use crate::locale::Locale;

use self::inputs::SecurityInputs;
use self::state::SecuritySettingState;

pub mod actions;
mod dialogs;
mod file_picker;
mod import_dialog;
mod inputs;
mod known_hosts_view;
mod operations;
mod rename_dialog;
mod saved_secrets_view;
mod ssh_keys_view;
pub mod state;
#[cfg(test)]
mod tests;
pub mod validation;
mod vault_cards;
mod vault_forms;
mod vault_unlock;
mod verification_dialog;
mod view;
mod view_common;

/// The whole panel and its debug selectors.
pub const PAGE_ID: &str = "settings-security-page";

// Saved passwords: the status, the mode choices and the keyring alert.
pub const STORAGE_SECTION_ID: &str = "settings-security-storage";
pub const STATUS_ROW_ID: &str = "settings-security-status";
pub const STATUS_MESSAGE_ID: &str = "settings-security-status-message";
pub const STATUS_BADGE_ID: &str = "settings-security-status-badge";
pub const MODE_ROW_ID: &str = "settings-security-mode";
pub const MODE_DESCRIPTION_ID: &str = "settings-security-mode-description";
pub const MODE_SYSTEM_ID: &str = "settings-security-mode-system";
pub const MODE_PASSWORD_ID: &str = "settings-security-mode-password";
pub const MODE_MEMORY_ID: &str = "settings-security-mode-memory";
pub const KEYRING_ALERT_ID: &str = "settings-security-keyring-unavailable";

// Choosing the first master password of password mode.
pub const CHOOSE_PASSWORD_CARD_ID: &str = "settings-security-choose-password";
pub const CHOOSE_PASSWORD_NEW_ID: &str = "settings-security-choose-new-password";
pub const CHOOSE_PASSWORD_CONFIRM_ID: &str = "settings-security-choose-confirm-password";
pub const CHOOSE_PASSWORD_SUBMIT_ID: &str = "settings-security-choose-submit";
pub const CHOOSE_PASSWORD_CANCEL_ID: &str = "settings-security-choose-cancel";

// Unlocking, migrating and recovering saved passwords.
pub const UNLOCK_CARD_ID: &str = "settings-security-unlock";
pub const UNLOCK_PASSWORD_ID: &str = "settings-security-unlock-password";
pub const UNLOCK_NEW_PASSWORD_ID: &str = "settings-security-unlock-new-password";
pub const UNLOCK_CONFIRM_PASSWORD_ID: &str = "settings-security-unlock-confirm-password";
pub const UNLOCK_SUBMIT_ID: &str = "settings-security-unlock-submit";

// The failed automatic unlock: try again or start over.
pub const SYSTEM_UNLOCK_CARD_ID: &str = "settings-security-system-unlock-failed";
pub const SYSTEM_UNLOCK_RETRY_ID: &str = "settings-security-system-unlock-retry";
pub const SYSTEM_UNLOCK_RESET_ID: &str = "settings-security-system-unlock-reset";

// Locking, the master password and the startup prompt.
pub const LOCK_CARD_ID: &str = "settings-security-lock";
pub const LOCK_BUTTON_ID: &str = "settings-security-lock-button";
pub const MASTER_PASSWORD_CARD_ID: &str = "settings-security-master-password";
pub const RECOVERY_IS_SET_ID: &str = "settings-security-recovery-is-set";
pub const CURRENT_PASSWORD_ID: &str = "settings-security-current-password";
pub const NEW_PASSWORD_ID: &str = "settings-security-new-password";
pub const CONFIRM_PASSWORD_ID: &str = "settings-security-confirm-password";
pub const CHANGE_PASSWORD_ID: &str = "settings-security-change-password";
pub const REMOVE_RECOVERY_ID: &str = "settings-security-remove-recovery";
pub const STARTUP_PROMPT_CARD_ID: &str = "settings-security-startup-prompt";
pub const STARTUP_PROMPT_SWITCH_ID: &str = "settings-security-startup-prompt-switch";
pub const VAULT_ERROR_ID: &str = "settings-security-error";

// The list of saved passwords.
pub const SAVED_SECRETS_CARD_ID: &str = "settings-security-saved-secrets";
pub const SAVED_SECRETS_COUNT_ID: &str = "settings-security-saved-secrets-count";
pub const SAVED_SECRETS_EMPTY_ID: &str = "settings-security-saved-secrets-empty";
pub const SAVED_SECRET_REVEAL_ERROR_ID: &str = "settings-security-reveal-error";
pub const SAVED_SECRET_ROW_PREFIX: &str = "settings-security-secret-row-";
pub const SAVED_SECRET_VALUE_PREFIX: &str = "settings-security-secret-value-";
pub const SAVED_SECRET_REVEAL_PREFIX: &str = "settings-security-secret-reveal-";
pub const SAVED_SECRET_COPY_PREFIX: &str = "settings-security-secret-copy-";
pub const SAVED_SECRET_DELETE_PREFIX: &str = "settings-security-secret-delete-";

// The SSH key vault.
pub const SSH_KEYS_CARD_ID: &str = "settings-security-ssh-keys";
pub const SSH_KEYS_COUNT_ID: &str = "settings-security-ssh-keys-count";
pub const SSH_KEYS_IMPORT_ID: &str = "settings-security-ssh-keys-import";
pub const SSH_KEYS_NOTICE_ID: &str = "settings-security-ssh-keys-notice";
pub const SSH_KEYS_EMPTY_ID: &str = "settings-security-ssh-keys-empty";
pub const SSH_KEYS_ERROR_ID: &str = "settings-security-ssh-keys-error";
pub const SSH_KEY_ROW_PREFIX: &str = "settings-security-key-row-";
pub const SSH_KEY_RENAME_PREFIX: &str = "settings-security-key-rename-";
pub const SSH_KEY_EXPORT_PREFIX: &str = "settings-security-key-export-";
pub const SSH_KEY_DELETE_PREFIX: &str = "settings-security-key-delete-";

// The trusted host keys.
pub const KNOWN_HOSTS_CARD_ID: &str = "settings-security-known-hosts";
pub const KNOWN_HOSTS_COUNT_ID: &str = "settings-security-known-hosts-count";
pub const KNOWN_HOSTS_SEARCH_ID: &str = "settings-security-known-hosts-search";
pub const KNOWN_HOSTS_SELECT_ALL_ID: &str = "settings-security-known-hosts-select-all";
pub const KNOWN_HOSTS_DELETE_SELECTED_ID: &str = "settings-security-known-hosts-delete-selected";
pub const KNOWN_HOSTS_EMPTY_ID: &str = "settings-security-known-hosts-empty";
pub const KNOWN_HOSTS_NO_MATCHES_ID: &str = "settings-security-known-hosts-no-matches";
pub const KNOWN_HOSTS_ERROR_ID: &str = "settings-security-known-hosts-error";
pub const KNOWN_HOST_ROW_PREFIX: &str = "settings-security-host-row-";
pub const KNOWN_HOST_TOGGLE_PREFIX: &str = "settings-security-host-toggle-";
pub const KNOWN_HOST_DELETE_PREFIX: &str = "settings-security-host-delete-";

// The confirmation dialog for a destructive change.
pub const CONFIRM_DIALOG_ID: &str = "settings-security-confirm-dialog";
pub const CONFIRM_TRAP_ID: &str = "settings-security-confirm-focus-trap";
pub const CONFIRM_CANCEL_ID: &str = "settings-security-confirm-cancel";
pub const CONFIRM_ACCEPT_ID: &str = "settings-security-confirm-accept";

// The verification prompt before a saved password is shown.
pub const VERIFY_DIALOG_ID: &str = "settings-security-verify-dialog";
pub const VERIFY_TRAP_ID: &str = "settings-security-verify-focus-trap";
pub const VERIFY_PASSWORD_ID: &str = "settings-security-verify-password";
pub const VERIFY_ERROR_ID: &str = "settings-security-verify-error";
pub const VERIFY_SUBMIT_ID: &str = "settings-security-verify-submit";
pub const VERIFY_CANCEL_ID: &str = "settings-security-verify-cancel";

// The import-key dialog.
pub const IMPORT_DIALOG_ID: &str = "settings-security-import-dialog";
pub const IMPORT_TRAP_ID: &str = "settings-security-import-focus-trap";
pub const IMPORT_SOURCE_FILE_ID: &str = "settings-security-import-source-file";
pub const IMPORT_SOURCE_PASTE_ID: &str = "settings-security-import-source-paste";
pub const IMPORT_PATH_ID: &str = "settings-security-import-path";
pub const IMPORT_PATH_BROWSE_ID: &str = "settings-security-import-path-browse";
pub const IMPORT_PEM_ID: &str = "settings-security-import-pem";
pub const IMPORT_NAME_ID: &str = "settings-security-import-name";
pub const IMPORT_PASSPHRASE_ID: &str = "settings-security-import-passphrase";
pub const IMPORT_REMEMBER_ID: &str = "settings-security-import-remember";
pub const IMPORT_CERTIFICATE_ID: &str = "settings-security-import-certificate";
pub const IMPORT_CERTIFICATE_BROWSE_ID: &str = "settings-security-import-certificate-browse";
pub const IMPORT_ERROR_ID: &str = "settings-security-import-error";
pub const IMPORT_SUBMIT_ID: &str = "settings-security-import-submit";
pub const IMPORT_CANCEL_ID: &str = "settings-security-import-cancel";

// The rename-key dialog.
pub const RENAME_DIALOG_ID: &str = "settings-security-rename-dialog";
pub const RENAME_TRAP_ID: &str = "settings-security-rename-focus-trap";
pub const RENAME_NAME_ID: &str = "settings-security-rename-name";
pub const RENAME_ERROR_ID: &str = "settings-security-rename-error";
pub const RENAME_SUBMIT_ID: &str = "settings-security-rename-submit";
pub const RENAME_CANCEL_ID: &str = "settings-security-rename-cancel";

/// Everything the security settings page shows and everything it holds.
///
/// The entity is only built when the window has services, so the settings
/// route still works in captures that mount the page without a backend.
pub struct SecuritySetting {
    pub(crate) services: Arc<AppServices>,
    pub(crate) config: Entity<ConfigState>,
    pub(crate) locale: Entity<Locale>,
    pub(crate) theme: Theme,
    pub(crate) state: SecuritySettingState,
    /// The page's text inputs; `None` while the page is closed, so dropping
    /// them also drops every typed password.
    pub(crate) inputs: Option<SecurityInputs>,
    pub(crate) focus: FocusHandle,
    pub(super) open: bool,
    /// Changes on every open and close, so a late result is dropped.
    pub(super) generation: u64,
    _locale_observer: Option<Subscription>,
}

impl SecuritySetting {
    /// Builds the page model over the shared services and live config.
    pub fn new(
        services: Arc<AppServices>,
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let observer = cx.observe(&locale, |_, _, cx| cx.notify());
        Self {
            services,
            config,
            locale,
            theme,
            state: SecuritySettingState::default(),
            inputs: None,
            focus: cx.focus_handle(),
            open: false,
            generation: 0,
            _locale_observer: Some(observer),
        }
    }

    /// The model the view renders.
    pub fn state(&self) -> &SecuritySettingState {
        &self.state
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Loads the status and every list each time the page opens, so a change
    /// made elsewhere is never shown stale. The inputs start empty.
    pub fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.state = SecuritySettingState {
            prompt_unlock_on_startup: self.config.read(cx).prompt_unlock_vault_on_startup(),
            ..SecuritySettingState::default()
        };
        self.inputs = Some(SecurityInputs::new(window, cx));
        self.set_placeholders(window, cx);
        self.load(cx);
        cx.notify();
    }

    /// Whether the page can close without losing a running write. An open
    /// dialog that is not writing is dismissed by closing.
    pub fn can_close(&self) -> bool {
        !self.state.submitting()
    }

    /// Closes the page, drops every input and forgets every secret it held.
    pub fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if !self.can_close() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.inputs = None;
        self.state = SecuritySettingState::default();
        self.open = false;
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    /// Whether a sub-dialog is open, so Escape can dismiss it first.
    pub fn dialog_open(&self) -> bool {
        self.state.confirm.is_some()
            || self.state.verification.is_some()
            || self.state.import_key.is_some()
            || self.state.rename_key.is_some()
    }

    /// Dismisses an open dialog for Escape. Returns whether Escape was used,
    /// and keeps a dialog open while its write is still running.
    pub fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dialog_open() {
            return false;
        }
        if self.state.submitting() {
            return true;
        }
        self.state.confirm = None;
        self.state.clear_sensitive_fields();
        self.clear_dialog_fields(window, cx);
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    pub fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        view::render(self, window, cx)
    }

    /// The modal layer the settings page mounts above its content.
    pub fn dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        dialogs::render(self, window, cx)
    }

    pub fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a security label: {error}");
            key.as_str().to_string()
        })
    }

    pub fn translated(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a security message: {error}");
                request.key.as_str().to_string()
            })
    }
}
