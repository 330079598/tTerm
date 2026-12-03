//! The Port Forwarding page's writes and its dialog state.
//!
//! Saving, deleting and resetting run on the shared runtime; the view keeps
//! the last failure on a dismissible banner so a card action never fails
//! silently. Starting a rule lives in [`super::start`] because it may need
//! several rounds of credentials.

use std::sync::Arc;

use gpui_kit::{App, ClipboardItem, Context, Entity, Window};
use tterm_core::events::tunnel::TunnelState;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::tunnel::credentials::TunnelCredentials;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

use super::actions;
use super::confirm::{TunnelConfirmAction, TunnelConfirmState};
use super::data::TunnelPageData;
use super::editor::TunnelEditorState;
use super::editor_dialog;
use super::view::TunnelPageView;

/// The services and loaded data the page's dialogs and card actions use.
#[derive(Clone)]
pub(super) struct PageActions {
    pub(super) services: Arc<AppServices>,
    pub(super) data: Entity<TunnelPageData>,
}

impl TunnelPageView {
    /// Opens the editor on `rule`, or on a fresh draft when it is `None`.
    pub(super) fn open_editor(
        &mut self,
        rule: Option<&TunnelRule>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(actions) = self.actions.as_ref() else {
            return;
        };
        let draft = match rule {
            Some(rule) => super::draft::TunnelRuleDraft::for_edit(rule),
            None => {
                let profiles = actions.data.read(cx).model().profiles.clone();
                editor_dialog::new_draft(&profiles)
            }
        };
        let placeholder = self.text(cx, keys::tunnels::FORM_NAME_PLACEHOLDER);
        self.editor = Some(TunnelEditorState::new(draft, placeholder, window, cx));
        cx.notify();
    }

    /// Closes the editor and drops its draft, including a typed secret.
    pub(super) fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.take().is_none() {
            return;
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn set_editor_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.set_profile(profile_id);
        cx.notify();
    }

    pub(super) fn set_editor_kind(
        &mut self,
        kind: TunnelKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.set_kind(kind, window, cx);
        cx.notify();
    }

    pub(super) fn toggle_editor_auto_start(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.set_auto_start(!editor.draft.auto_start);
        cx.notify();
    }

    /// Mirrors the inputs into the draft after any field change.
    pub(super) fn sync_editor_draft(&mut self, cx: &App) {
        if let Some(editor) = self.editor.as_mut() {
            editor.sync(cx);
        }
    }

    /// Validates and saves the open editor, keeping it open when the service
    /// refuses the rule.
    pub(super) fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prepared) = self.prepare_save(cx) else {
            return;
        };
        let rule = match prepared {
            Ok(rule) => rule,
            Err(error) => {
                self.show_draft_error(error, cx);
                return;
            }
        };
        let was_active = self.rule_is_active(&rule.id, cx);
        let Some(actions) = self.actions.clone() else {
            return;
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = actions::save_tunnel(&actions.services, rule.clone()).await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_save(was_active, result, window, cx);
                });
            });
        })
        .detach();
    }

    /// Reads the open editor's draft and marks it saving, or reports the field
    /// that stopped the draft from becoming a rule.
    fn prepare_save(
        &mut self,
        cx: &App,
    ) -> Option<Result<TunnelRule, super::draft::TunnelDraftError>> {
        let editor = self.editor.as_mut()?;
        if editor.saving {
            return None;
        }
        editor.sync(cx);
        editor.error = None;
        editor.save_error = None;
        let result = editor.draft.to_rule();
        if result.is_ok() {
            editor.saving = true;
        }
        Some(result)
    }

    fn show_draft_error(&mut self, error: super::draft::TunnelDraftError, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        match error.message() {
            Some(message) => editor.save_error = Some(message.to_string()),
            None => editor.error = Some(error),
        }
        cx.notify();
    }

    fn finish_save(
        &mut self,
        was_active: bool,
        result: Result<TunnelRule, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible {
            return;
        }
        match result {
            Ok(saved) => {
                self.editor = None;
                self.focus.focus(window, cx);
                self.refresh(cx);
                if was_active {
                    self.restart_after_save(saved, window, cx);
                }
                cx.notify();
            }
            Err(error) => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.saving = false;
                    editor.save_error = Some(error);
                }
                cx.notify();
            }
        }
    }

    /// Applies an edit to a running rule by stopping and starting it again.
    fn restart_after_save(
        &mut self,
        rule: TunnelRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(actions) = self.actions.clone() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = actions::stop_tunnel(&actions.services, rule.id.clone()).await {
                let _ = cx.update(|_, app| {
                    let _ = this.update(app, |this, cx| {
                        let message = this.failure(keys::tunnels::STOP_FAILED, &error, cx);
                        this.action_error = Some(message);
                        cx.notify();
                    });
                });
                return;
            }
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.begin_start(rule, TunnelCredentials::default(), window, cx);
                });
            });
        })
        .detach();
    }

    /// The live state of one rule, when the list has it.
    pub(super) fn rule_state(&self, id: &str, cx: &App) -> Option<TunnelState> {
        let actions = self.actions.as_ref()?;
        actions
            .data
            .read(cx)
            .model()
            .rules
            .iter()
            .find(|row| row.rule.id == id)
            .map(|row| row.status.state)
    }

    pub(super) fn rule_is_active(&self, id: &str, cx: &App) -> bool {
        self.rule_state(id, cx).is_some_and(TunnelState::is_active)
    }

    /// Opens the delete confirmation for `rule`.
    pub(super) fn request_delete(
        &mut self,
        rule: TunnelRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_confirm(TunnelConfirmAction::Delete(rule), window, cx);
    }

    /// Opens the reset-traffic confirmation for `rule`.
    pub(super) fn request_reset(
        &mut self,
        rule: TunnelRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_confirm(TunnelConfirmAction::ResetTraffic(rule), window, cx);
    }

    fn request_confirm(
        &mut self,
        action: TunnelConfirmAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions.is_none() || self.busy_rule_id.is_some() || self.confirm.is_some() {
            return;
        }
        self.confirm = Some(TunnelConfirmState::new(action));
        // The dialog has no text field, so give the keyboard to the trap,
        // which is what makes Escape dismiss this dialog instead of the page.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the confirmation without changing anything.
    pub(super) fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if self.confirm.take().is_none() {
            return;
        }
        cx.notify();
    }

    /// Performs the write the confirmation names, keeping the dialog open
    /// with its buttons disabled until the service reports back.
    pub(super) fn confirm_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((rule, deleting)) = self.confirm.as_mut().and_then(|state| {
            if state.busy {
                return None;
            }
            state.busy = true;
            Some(match state.action.clone() {
                TunnelConfirmAction::Delete(rule) => (rule, true),
                TunnelConfirmAction::ResetTraffic(rule) => (rule, false),
            })
        }) else {
            return;
        };
        let Some(actions) = self.actions.clone() else {
            return;
        };
        if self.busy_rule_id.is_some() {
            return;
        }
        self.busy_rule_id = Some(rule.id.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let id = rule.id.clone();
            let result = if deleting {
                actions::delete_tunnel(&actions.services, id.clone()).await
            } else {
                actions::reset_tunnel_traffic(&actions.services, id.clone()).await
            };
            let _ = cx.update(|_, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_confirm(id, deleting, result, cx);
                });
            });
        })
        .detach();
    }

    fn finish_confirm(
        &mut self,
        id: String,
        deleting: bool,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.confirm = None;
        if self.busy_rule_id.as_deref() == Some(id.as_str()) {
            self.busy_rule_id = None;
        }
        if !self.visible {
            return;
        }
        if let Err(error) = result {
            let key = if deleting {
                keys::tunnels::DELETE_FAILED
            } else {
                keys::tunnels::STATS_RESET_FAILED
            };
            let message = self.failure(key, &error, cx);
            self.action_error = Some(message);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Puts a client address on the clipboard.
    pub(super) fn copy_address(&mut self, address: String, cx: &mut Context<Self>) {
        if address.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(address));
    }

    /// Hands a URL to the system browser and reports a failure it returns.
    pub(super) fn open_url(&mut self, url: String, cx: &mut Context<Self>) {
        let Some(actions) = self.actions.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let open = Arc::clone(&actions.services.shared.platform.open);
            if let Err(error) = open.open_url(url).await {
                let _ = this.update(cx, |this, cx| {
                    let message = this.failure(keys::tunnels::OPEN_FAILED, &error, cx);
                    this.action_error = Some(message);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Reloads the rules, statuses and saved hosts after a write.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(actions) = self.actions.as_ref() else {
            return;
        };
        actions.data.update(cx, |data, cx| data.refresh(cx));
    }

    pub(super) fn dismiss_action_error(&mut self, cx: &mut Context<Self>) {
        if self.action_error.take().is_some() {
            cx.notify();
        }
    }

    /// Closes the topmost dialog and reports whether one was open.
    pub(super) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor.is_some() {
            if !self.editor.as_ref().is_some_and(|editor| editor.saving) {
                self.close_editor(window, cx);
            }
            return true;
        }
        if self.credentials.is_some() {
            if !self
                .credentials
                .as_ref()
                .is_some_and(|state| state.flow.busy)
            {
                self.cancel_credentials(window, cx);
            }
            return true;
        }
        if self.confirm.is_some() {
            if !self.confirm.as_ref().is_some_and(|state| state.busy) {
                self.cancel_confirm(cx);
            }
            return true;
        }
        false
    }

    /// Formats a failed action's title with the service's own message.
    pub(super) fn failure(&self, key: TranslationKey, error: &str, cx: &App) -> String {
        format!("{}: {error}", self.text(cx, key))
    }
}
