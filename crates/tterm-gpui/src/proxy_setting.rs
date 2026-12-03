//! The proxies settings page: saved proxy servers and the device default.
//!
//! The page is a native front end over the same core proxy services the Tauri
//! commands use. Loading, saving and deleting run on the shared runtime, and
//! the page keeps the last error for each operation so the view can say what
//! to fix. The default proxy is a device setting saved through the live
//! [`crate::config_state::ConfigState`], never through a second config writer.

use std::sync::Arc;

use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::config_state::ConfigState;
use crate::locale::Locale;

use self::state::ProxySettingState;

pub mod actions;
mod delete_dialog;
mod dialog;
pub mod draft;
mod editor;
mod editor_view;
mod operations;
pub mod state;
#[cfg(test)]
mod tests;
mod view;

pub(crate) use self::editor::ProxyEditor;

/// The whole proxies panel and its debug selector.
pub(crate) const PAGE_ID: &str = "settings-proxies-page";
pub(crate) const DEFAULT_ROW_ID: &str = "settings-proxies-default";
pub(crate) const DEFAULT_CHOICES_ID: &str = "settings-proxies-default-choices";
pub(crate) const DEFAULT_NONE_ID: &str = "settings-proxies-default-none";
pub(crate) const DEFAULT_MISSING_ID: &str = "settings-proxies-default-missing";
pub(crate) const DEFAULT_OPTION_PREFIX: &str = "settings-proxies-default-option-";
pub(crate) const DEFAULT_SAVE_ERROR_ID: &str = "settings-proxies-default-error";
pub(crate) const LIST_CARD_ID: &str = "settings-proxies-list";
pub(crate) const ADD_ID: &str = "settings-proxies-add";
pub(crate) const LINE_ERROR_ID: &str = "settings-proxies-load-error";
pub(crate) const EMPTY_ID: &str = "settings-proxies-empty";
pub(crate) const DELETE_ERROR_ID: &str = "settings-proxies-delete-error";
pub(crate) const FIRST_HOP_NOTE_ID: &str = "settings-proxies-first-hop-note";
pub(crate) const ROW_PREFIX: &str = "settings-proxies-row-";
pub(crate) const DEFAULT_BADGE_PREFIX: &str = "settings-proxies-badge-";
pub(crate) const SUMMARY_PREFIX: &str = "settings-proxies-summary-";
pub(crate) const EDIT_PREFIX: &str = "settings-proxies-edit-";
pub(crate) const DELETE_PREFIX: &str = "settings-proxies-delete-";

/// The add/edit dialog, its fields and its footer actions.
pub(crate) const EDITOR_ID: &str = "settings-proxies-editor";
pub(crate) const EDITOR_TRAP_ID: &str = "settings-proxies-editor-focus-trap";
pub(crate) const NAME_FIELD_ID: &str = "settings-proxies-field-name";
pub(crate) const KIND_CHOICES_ID: &str = "settings-proxies-field-kind";
pub(crate) const KIND_OPTION_PREFIX: &str = "settings-proxies-kind-";
pub(crate) const HOST_FIELD_ID: &str = "settings-proxies-field-host";
pub(crate) const PORT_FIELD_ID: &str = "settings-proxies-field-port";
pub(crate) const USERNAME_FIELD_ID: &str = "settings-proxies-field-username";
pub(crate) const PASSWORD_FIELD_ID: &str = "settings-proxies-field-password";
pub(crate) const PASSWORD_SAVED_BADGE_ID: &str = "settings-proxies-password-saved";
pub(crate) const CLEAR_PASSWORD_ID: &str = "settings-proxies-clear-password";
pub(crate) const COMMAND_FIELD_ID: &str = "settings-proxies-field-command";
pub(crate) const EDITOR_ERROR_ID: &str = "settings-proxies-editor-error";
pub(crate) const SAVE_ID: &str = "settings-proxies-save";
pub(crate) const CANCEL_ID: &str = "settings-proxies-cancel";

/// The delete confirmation dialog.
pub(crate) const DELETE_DIALOG_ID: &str = "settings-proxies-delete-dialog";
pub(crate) const DELETE_TRAP_ID: &str = "settings-proxies-delete-focus-trap";
pub(crate) const DELETE_CANCEL_ID: &str = "settings-proxies-delete-cancel";
pub(crate) const DELETE_CONFIRM_ID: &str = "settings-proxies-delete-confirm";

/// The saved proxies list, the default choice and the open dialog.
///
/// The entity is only built when the window has services, so the settings
/// route still works in captures that mount the page without a backend.
pub(crate) struct ProxySetting {
    pub(crate) services: Arc<AppServices>,
    pub(crate) config: Entity<ConfigState>,
    pub(crate) locale: Entity<Locale>,
    pub(crate) theme: Theme,
    pub(crate) state: ProxySettingState,
    /// The open add/edit dialog, including its draft and text inputs.
    pub(crate) editor: Option<ProxyEditor>,
    pub(crate) focus: FocusHandle,
    pub(super) open: bool,
    pub(super) generation: u64,
    _locale_observer: Option<Subscription>,
}

impl ProxySetting {
    pub(crate) fn new(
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
            state: ProxySettingState::default(),
            editor: None,
            focus: cx.focus_handle(),
            open: false,
            generation: 0,
            _locale_observer: Some(observer),
        }
    }

    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Loads the saved proxies and this device's default each time the page
    /// opens, so a change made elsewhere is never shown stale.
    pub(crate) fn open_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.state = ProxySettingState {
            default_proxy_id: self.config.read(cx).config().default_proxy_id.clone(),
            ..ProxySettingState::default()
        };
        self.editor = None;
        self.load(cx);
        cx.notify();
    }

    pub(crate) fn can_close(&self) -> bool {
        !self.state.saving && self.state.deleting_id.is_none()
    }

    /// Closes the page, dismissing any open dialog once no write is running.
    pub(crate) fn close_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if !self.can_close() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.editor = None;
        self.state = ProxySettingState::default();
        self.open = false;
        cx.notify();
        true
    }

    /// Dismisses an open dialog for Escape. Returns whether Escape was used,
    /// and keeps a dialog open while its write is still running.
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.pending_delete.is_some() {
            if self.state.deleting_id.is_none() {
                self.state.pending_delete = None;
                self.state.delete_error = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            return true;
        }
        if self.editor.is_some() {
            if !self.state.saving {
                self.cancel_editor(window, cx);
            }
            return true;
        }
        false
    }

    /// Whether a sub-dialog is open, so Escape can dismiss it first.
    pub(crate) fn dialog_open(&self) -> bool {
        self.editor.is_some() || self.state.pending_delete.is_some()
    }

    pub(crate) fn render(&mut self, cx: &mut Context<Self>) -> AnyElement {
        view::render(self, cx)
    }

    /// The modal layer the settings page mounts above its content.
    pub(crate) fn dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.editor.is_some() {
            return Some(editor_view::render(self, window, cx));
        }
        if self.state.pending_delete.is_some() {
            return Some(delete_dialog::render(self, cx));
        }
        None
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a proxies label: {error}");
            key.as_str().to_string()
        })
    }

    pub(crate) fn translated(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a proxies message: {error}");
                request.key.as_str().to_string()
            })
    }

    /// The delete confirmation, pluralised with the number of hosts using it.
    pub(crate) fn delete_message(&self, cx: &App) -> Option<String> {
        let pending = self.state.pending_delete.as_ref()?;
        let name = pending.server.server.name.clone();
        let arguments = [("name", ArgumentValue::Text(name.as_str()))];
        if pending.profile_count > 0 {
            return Some(
                self.translated(
                    cx,
                    TranslationRequest::new(keys::proxies::DELETE_CONFIRM_IN_USE)
                        .count(pending.profile_count as f64)
                        .arguments(&arguments),
                ),
            );
        }
        Some(self.translated(
            cx,
            TranslationRequest::new(keys::proxies::DELETE_CONFIRM).arguments(&arguments),
        ))
    }
}
