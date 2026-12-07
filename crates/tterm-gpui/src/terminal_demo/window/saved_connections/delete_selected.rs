//! Deleting the checked saved connections.
//!
//! The confirmation is inline so the destructive action stays inside the
//! picker. The write goes through the shared profile service, which also
//! removes each profile's stored secrets and stops its tunnels. A row's own
//! delete action reuses the same confirmation for that one profile, so the
//! checked rows and their bulk confirmation stay untouched.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, MouseButton, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::profiles::service::delete_profiles;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;

use super::SavedConnectionsUi;

pub(super) const DELETE_BUTTON_ID: &str = "saved-connections-delete-selected";
pub(super) const DELETE_PANEL_ID: &str = "saved-connections-delete-panel";
pub(super) const DELETE_CONFIRM_ID: &str = "saved-connections-delete-confirm";
pub(super) const DELETE_CANCEL_ID: &str = "saved-connections-delete-cancel";
pub(super) const DELETE_ERROR_ID: &str = "saved-connections-delete-error";

/// The pending delete confirmation and its last result.
#[derive(Default)]
pub(super) struct DeleteConfirm {
    open: bool,
    deleting: bool,
    error: Option<String>,
    /// The one profile a row's delete action targets. `None` means the
    /// confirmation covers the checked rows instead.
    single_target_id: Option<String>,
    #[cfg(test)]
    injected: Option<Result<(), String>>,
    /// The ids last handed to the delete operation, for tests.
    #[cfg(test)]
    last_request: Option<Vec<String>>,
}

impl DeleteConfirm {
    pub(super) fn reset(&mut self) {
        self.open = false;
        self.deleting = false;
        self.error = None;
        self.single_target_id = None;
    }
}

impl SavedConnectionsUi {
    /// Whether the confirmation is waiting for a yes or a no.
    pub(super) fn delete_confirm_is_open(&self) -> bool {
        self.delete_confirm.open
    }

    /// The footer entry to the confirmation. It needs a checked row and no
    /// other dialog or panel to be open.
    pub(super) fn delete_selected_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED);
        let disabled = self.loading
            || self.opening
            || self.editor.is_some()
            || self.import.is_some()
            || self.move_picker_is_open()
            || !self.has_checked();
        button(
            DELETE_BUTTON_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| DELETE_BUTTON_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .when(!disabled, |delete_button| {
            delete_button.on_click(cx.listener(|this, _, _, cx| this.open_delete_confirm(cx)))
        })
    }

    /// Asks for one confirmation; the selection itself is unchanged.
    pub(super) fn open_delete_confirm(&mut self, cx: &mut Context<Self>) {
        if !self.open
            || self.loading
            || self.opening
            || !self.has_checked()
            || self.move_picker_is_open()
        {
            return;
        }
        self.group_admin.reset();
        self.delete_confirm.open = true;
        self.delete_confirm.single_target_id = None;
        self.delete_confirm.deleting = false;
        self.delete_confirm.error = None;
        cx.notify();
    }

    /// Asks for one confirmation covering a single row, leaving the checked
    /// rows as they are.
    pub(super) fn open_single_delete_confirm(
        &mut self,
        profile_id: String,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.loading || self.opening || self.move_picker_is_open() {
            return;
        }
        if !self.profiles.iter().any(|profile| profile.id == profile_id) {
            return;
        }
        self.group_admin.reset();
        self.delete_confirm.open = true;
        self.delete_confirm.single_target_id = Some(profile_id);
        self.delete_confirm.deleting = false;
        self.delete_confirm.error = None;
        cx.notify();
    }

    pub(super) fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        if !self.delete_confirm.open || self.delete_confirm.deleting {
            return;
        }
        self.delete_confirm.reset();
        cx.notify();
    }

    /// Deletes the confirmed profiles once, after the user confirms them.
    pub(super) fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || !self.delete_confirm.open || self.delete_confirm.deleting {
            return;
        }
        let single = self.delete_confirm.single_target_id.clone();
        let ids = match single.as_deref() {
            Some(id) => vec![id.to_string()],
            None => self.move_selection.checked_ids(),
        };
        if ids.is_empty() {
            self.delete_confirm.reset();
            cx.notify();
            return;
        }
        if let Some(id) = single.as_deref() {
            self.forget_checked(id);
        }
        self.delete_confirm.deleting = true;
        self.delete_confirm.error = None;
        cx.notify();

        let generation = self.generation;
        #[cfg(test)]
        {
            self.delete_confirm.last_request = Some(ids.clone());
            if let Some(result) = self.delete_confirm.injected.clone() {
                self.finish_delete(generation, result, window, cx);
                return;
            }
        }

        let runtime = self.services.shared.runtime.clone();
        let secrets = self.services.shared.secrets.clone();
        let tunnels = Arc::clone(&self.services.app.tunnels);
        let task = runtime.spawn(async move { delete_profiles(&secrets, &tunnels, ids).await });
        cx.spawn_in(window, async move |this, cx| {
            let result = match task.await {
                Ok(result) => result,
                Err(error) => Err(format!("Failed to delete the saved connections: {error}")),
            };
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.finish_delete(generation, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_delete(
        &mut self,
        generation: u64,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.generation {
            return;
        }
        let deleted = self.text(cx, keys::SAVED_CONNECTIONS_DELETED);
        let delete_failed = self.text(cx, keys::SAVED_CONNECTIONS_DELETE_FAILED);
        let single = self.delete_confirm.single_target_id.is_some();
        self.delete_confirm.deleting = false;
        match result {
            Ok(()) => {
                // A bulk delete consumed every checked row; a single one
                // leaves the rows checked for another action.
                if !single {
                    self.move_selection.clear();
                }
                self.delete_confirm.reset();
                self.notice = Some(deleted);
                self.error = None;
                self.selected_id = None;
                self.select_after_load = None;
                self.loading = true;
                cx.notify();
                self.load(window, cx);
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to delete saved SSH connections: {error}");
                self.delete_confirm.error = Some(delete_failed);
                cx.notify();
            }
        }
    }

    /// The inline confirmation shown under the search controls.
    pub(super) fn delete_confirm_panel(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.delete_confirm.open {
            return None;
        }
        let colors = self.theme.colors;
        let question = self.delete_question(cx);
        let mut panel = div()
            .id(DELETE_PANEL_ID)
            .debug_selector(|| DELETE_PANEL_ID.to_string())
            .role(Role::Group)
            .aria_label(question.clone())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.destructive, 0.8))
            .bg(hsla(colors.muted, 0.35))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(question),
            );
        if let Some(name) = self.single_delete_name() {
            panel = panel.child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(name.to_string()),
            );
        }
        if let Some(error) = &self.delete_confirm.error {
            panel = panel.child(
                div()
                    .id(DELETE_ERROR_ID)
                    .debug_selector(|| DELETE_ERROR_ID.to_string())
                    .role(Role::Status)
                    .text_size(px(12.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        // One row's own delete asks Tauri's plain "Delete"; the bulk action
        // keeps naming the selection it removes.
        let delete_label = if self.delete_confirm.single_target_id.is_some() {
            self.text(cx, keys::connection::PROFILES_DELETE)
        } else {
            self.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED)
        };
        let busy = self.delete_confirm.deleting;
        let cancel = button(
            DELETE_CANCEL_ID,
            cancel_label.clone(),
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState {
                disabled: busy,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| DELETE_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .when(!busy, |cancel| {
            cancel.on_click(cx.listener(|this, _, _, cx| this.cancel_delete(cx)))
        });
        let confirm = button(
            DELETE_CONFIRM_ID,
            delete_label.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState {
                disabled: busy,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| DELETE_CONFIRM_ID.to_string())
        .role(Role::Button)
        .aria_label(delete_label)
        .when(!busy, |confirm| {
            confirm.on_click(cx.listener(|this, _, window, cx| {
                this.confirm_delete(window, cx);
            }))
        });
        Some(
            panel.child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(cancel)
                    .child(confirm),
            ),
        )
    }

    /// The question the open confirmation asks: one profile from a row's own
    /// action, or the number of checked rows for the bulk one.
    fn delete_question(&self, cx: &App) -> String {
        match self.delete_confirm.single_target_id.as_deref() {
            Some(_) => self.text(cx, keys::connection::PROFILES_DELETE_CONFIRM),
            None => self.delete_checked_question(cx),
        }
    }

    fn delete_checked_question(&self, cx: &App) -> String {
        let count = self.move_selection.checked_ids().len();
        let arguments = [("count", ArgumentValue::Number(count as f64))];
        self.locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::SAVED_CONNECTIONS_DELETE_CONFIRM)
                    .arguments(&arguments),
            )
            .unwrap_or_else(|_| self.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED))
    }

    /// The name of the one profile a row's confirmation targets.
    fn single_delete_name(&self) -> Option<&str> {
        let id = self.delete_confirm.single_target_id.as_deref()?;
        self.profiles
            .iter()
            .find(|profile| profile.id == id)
            .map(|profile| profile.name.as_str())
    }

    /// Drops one id from the checked rows, so a later bulk action cannot
    /// target the profile this confirmation is deleting.
    fn forget_checked(&mut self, profile_id: &str) {
        let remaining: Vec<String> = self
            .move_selection
            .checked_ids()
            .into_iter()
            .filter(|id| id != profile_id)
            .collect();
        let keep: HashSet<&str> = remaining.iter().map(String::as_str).collect();
        self.move_selection.retain_existing(&keep);
    }

    #[cfg(test)]
    pub(super) fn set_delete_result_for_test(&mut self, result: Result<(), String>) {
        self.delete_confirm.injected = Some(result);
    }

    #[cfg(test)]
    pub(super) fn last_delete_request_for_test(&self) -> Option<Vec<String>> {
        self.delete_confirm.last_request.clone()
    }

    #[cfg(test)]
    pub(super) fn single_delete_target_for_test(&self) -> Option<&str> {
        self.delete_confirm.single_target_id.as_deref()
    }

    #[cfg(test)]
    pub(super) fn delete_question_for_test(&self, cx: &App) -> String {
        self.delete_question(cx)
    }
}
