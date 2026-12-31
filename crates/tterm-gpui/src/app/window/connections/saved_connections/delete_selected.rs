//! Deleting the checked saved connections.
//!
//! The confirmation floats above the picker as the same centered destructive
//! dialog Tauri shows, including a warning when port-forwarding tunnels use a
//! profile that is about to be removed. The write goes through the shared
//! profile service, which also removes each profile's stored secrets and stops
//! its tunnels. A row's own delete action reuses the same confirmation for that
//! one profile, so the checked rows and their bulk confirmation stay untouched.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, MouseButton, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::profiles::service::delete_profiles;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;

use super::SavedConnectionsUi;

pub(super) const DELETE_BUTTON_ID: &str = "saved-connections-delete-selected";
pub(super) const DELETE_PANEL_ID: &str = "saved-connections-delete-panel";
pub(super) const DELETE_CONFIRM_ID: &str = "saved-connections-delete-confirm";
pub(super) const DELETE_CANCEL_ID: &str = "saved-connections-delete-cancel";
pub(super) const DELETE_ERROR_ID: &str = "saved-connections-delete-error";
pub(super) const DELETE_CLOSE_ID: &str = "saved-connections-delete-close";

const DELETE_TRAP_ID: &str = "saved-connections-delete-focus-trap";

/// The pending delete confirmation and its last result.
#[derive(Default)]
pub(super) struct DeleteConfirm {
    open: bool,
    deleting: bool,
    error: Option<String>,
    /// The one profile a row's delete action targets. `None` means the
    /// confirmation covers the checked rows instead.
    single_target_id: Option<String>,
    /// Names of the tunnels that use the profile or profiles being deleted.
    tunnel_names: Vec<String>,
    /// Invalidates a tunnel read that answers after the dialog was replaced.
    lookup_generation: u64,
    /// The ids handed to the write, so a successful finish can close their tabs.
    pending_ids: Vec<String>,
    #[cfg(test)]
    injected: Option<Result<(), String>>,
    #[cfg(test)]
    injected_tunnels: Option<Vec<String>>,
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
        self.tunnel_names.clear();
        self.pending_ids.clear();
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
        let ids = self.move_selection.checked_ids();
        self.begin_delete_confirm(None, ids, cx);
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
        let ids = vec![profile_id.clone()];
        self.begin_delete_confirm(Some(profile_id), ids, cx);
    }

    fn begin_delete_confirm(
        &mut self,
        single_target_id: Option<String>,
        ids: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.delete_confirm.open = true;
        self.delete_confirm.single_target_id = single_target_id;
        self.delete_confirm.deleting = false;
        self.delete_confirm.error = None;
        self.delete_confirm.tunnel_names.clear();
        self.delete_confirm.pending_ids.clear();
        self.delete_confirm.lookup_generation =
            self.delete_confirm.lookup_generation.wrapping_add(1);
        let generation = self.delete_confirm.lookup_generation;
        cx.notify();
        self.load_delete_tunnels(generation, ids, cx);
    }

    /// Reads the tunnels that use the targeted profiles, so the confirmation
    /// can warn that deleting them stops those tunnels.
    fn load_delete_tunnels(&mut self, generation: u64, ids: Vec<String>, cx: &mut Context<Self>) {
        #[cfg(test)]
        if let Some(names) = self.delete_confirm.injected_tunnels.clone() {
            if self.delete_confirm.open && self.delete_confirm.lookup_generation == generation {
                self.delete_confirm.tunnel_names = names;
                cx.notify();
            }
            return;
        }
        #[cfg(test)]
        {
            let names = match tterm_core::tunnel::storage::load_tunnels() {
                Ok(rules) => rules
                    .into_iter()
                    .filter(|rule| ids.iter().any(|id| id == &rule.profile_id))
                    .map(|rule| rule.name)
                    .collect::<Vec<_>>(),
                Err(_) => Vec::new(),
            };
            if self.delete_confirm.open && self.delete_confirm.lookup_generation == generation {
                self.delete_confirm.tunnel_names = names;
                cx.notify();
            }
        }
        #[cfg(not(test))]
        {
            let runtime = self.services.shared.runtime.clone();
            let task = runtime.spawn(tterm_core::tunnel::manager::list_tunnels_service());
            cx.spawn(async move |this, cx| {
                let names = match task.await {
                    Ok(Ok(rules)) => rules
                        .into_iter()
                        .filter(|rule| ids.iter().any(|id| id == &rule.profile_id))
                        .map(|rule| rule.name)
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                };
                let _ = this.update(cx, |this, cx| {
                    if !this.delete_confirm.open
                        || this.delete_confirm.lookup_generation != generation
                    {
                        return;
                    }
                    this.delete_confirm.tunnel_names = names;
                    cx.notify();
                });
            })
            .detach();
        }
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
        self.delete_confirm.pending_ids = ids.clone();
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
        let deleted_ids = std::mem::take(&mut self.delete_confirm.pending_ids);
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
                if let Some(workspace) = self.workspace.upgrade() {
                    workspace.update(cx, |workspace, cx| {
                        workspace.handle_deleted_profiles(&deleted_ids, window, cx);
                    });
                }
                cx.notify();
                self.load(window, cx);
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to delete saved SSH connections: {error}");
                self.delete_confirm.error = Some(delete_failed);
                if let Some(workspace) = self.workspace.upgrade() {
                    let title = self.text(cx, keys::COMMON_ERROR);
                    let description = error;
                    workspace.update(cx, |workspace, cx| {
                        workspace.push_toast(
                            ToastVariant::Destructive,
                            title,
                            Some(description),
                            cx,
                        );
                    });
                }
                cx.notify();
            }
        }
    }

    /// The centered destructive confirmation shown above the picker dialog.
    pub(super) fn delete_confirm_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.delete_confirm.open {
            return None;
        }
        let colors = self.theme.colors;
        let title = self.delete_title(cx);
        let description = self.delete_description(cx);
        let busy = self.delete_confirm.deleting;
        let title_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pr(px(20.0))
            .child(
                div()
                    .size(px(24.0))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .bg(modal_destructive_badge_bg(self.theme))
                    .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(18.0))
                    .line_height(px(22.0))
                    .font_weight(FontWeight(600.0))
                    .child(title.clone()),
            );
        let mut card = div()
            .id(DELETE_PANEL_ID)
            .debug_selector(|| DELETE_PANEL_ID.to_string())
            .relative()
            .role(Role::AlertDialog)
            .aria_label(title)
            .aria_description(description.clone())
            .w(px(448.0))
            .max_w_full()
            .min_w_0()
            .max_h_full()
            .min_h_0()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(modal_border(self.theme, true))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(title_row)
            .child(self.delete_description_rows(&description));
        if let Some(error) = &self.delete_confirm.error {
            card = card.child(
                div()
                    .id(DELETE_ERROR_ID)
                    .debug_selector(|| DELETE_ERROR_ID.to_string())
                    .role(Role::Status)
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        card = card
            .child(self.delete_modal_footer(busy, cx))
            .child(self.delete_modal_close_button(busy, cx));
        let trapped = card.focus_trap(DELETE_TRAP_ID, &self.focus_handle);
        Some(
            div()
                .id("saved-connections-delete-overlay")
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(self.theme))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.cancel_delete(cx);
                    }),
                )
                .child(modal_viewport_frame(trapped))
                .into_any_element(),
        )
    }

    fn delete_description_rows(&self, description: &str) -> Div {
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(self.theme.colors.muted_foreground, 1.0));
        for paragraph in description.split('\n').filter(|line| !line.is_empty()) {
            rows = rows.child(div().child(paragraph.to_string()));
        }
        rows
    }

    fn delete_modal_close_button(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        let tooltip_label = close_label.clone();
        let hover = modal_close_hover(self.theme);
        let mut close = div()
            .id(DELETE_CLOSE_ID)
            .debug_selector(|| DELETE_CLOSE_ID.to_string())
            .role(Role::Button)
            .aria_label(close_label)
            .absolute()
            .top(px(16.0))
            .right(px(16.0))
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .text_color(hsla(colors.foreground, 1.0))
            .opacity(if busy { 0.5 } else { 0.7 })
            .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
            .action_icon_if(!busy, X, hsla(colors.foreground, 1.0), 16.0);
        if !busy {
            close = close
                .cursor_pointer()
                .hover(move |style| style.bg(hover).opacity(1.0))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_delete(cx)));
        }
        close
    }

    fn delete_modal_footer(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        // One row's own delete asks Tauri's plain "Delete"; the bulk action
        // keeps naming the selection it removes.
        let delete_label = if self.delete_confirm.single_target_id.is_some() {
            self.text(cx, keys::connection::PROFILES_DELETE)
        } else {
            self.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED)
        };
        let cancel = button(
            DELETE_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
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
            ButtonSize::Default,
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
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(confirm)
    }

    /// The title above the delete question: one profile's delete names the
    /// action, while the bulk one names the selected rows.
    fn delete_title(&self, cx: &App) -> String {
        match self.delete_confirm.single_target_id.as_deref() {
            Some(_) => self.text(cx, keys::connection::PROFILES_DELETE),
            None => self.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED),
        }
    }

    /// The multiline description: the confirmation, then one profile's name or
    /// the selected count, and finally any tunnel-in-use warning.
    fn delete_description(&self, cx: &App) -> String {
        let question = match self.delete_confirm.single_target_id.as_deref() {
            Some(_) => {
                let confirm = self.text(cx, keys::connection::PROFILES_DELETE_CONFIRM);
                let name = self.single_delete_name().unwrap_or_default();
                format!("{confirm}\n\n{name}")
            }
            None => self.delete_checked_description(cx),
        };
        format!("{question}{}", self.delete_tunnel_note(cx))
    }

    fn delete_checked_description(&self, cx: &App) -> String {
        let count = self.move_selection.checked_ids().len();
        self.translated(
            cx,
            TranslationRequest::new(keys::profile_groups::DELETE_SELECTED_CONFIRM)
                .count(count as f64),
        )
    }

    /// The paragraph that warns about the tunnels a delete would stop.
    fn delete_tunnel_note(&self, cx: &App) -> String {
        let count = self.delete_confirm.tunnel_names.len();
        if count == 0 {
            return String::new();
        }
        let names = summarize_names(&self.delete_confirm.tunnel_names);
        let arguments = [("names", ArgumentValue::Text(names.as_str()))];
        let note = self.translated(
            cx,
            TranslationRequest::new(keys::profile_groups::TUNNEL_PROFILE_IN_USE)
                .count(count as f64)
                .arguments(&arguments),
        );
        format!("\n\n{note}")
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
    pub(super) fn set_delete_tunnels_for_test(&mut self, names: Vec<String>) {
        self.delete_confirm.injected_tunnels = Some(names);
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
        self.delete_description(cx)
            .split('\n')
            .next()
            .unwrap_or_default()
            .to_string()
    }

    #[cfg(test)]
    pub(super) fn delete_title_for_test(&self, cx: &App) -> String {
        self.delete_title(cx)
    }

    #[cfg(test)]
    pub(super) fn delete_description_for_test(&self, cx: &App) -> String {
        self.delete_description(cx)
    }

    #[cfg(test)]
    pub(super) fn delete_tunnel_names_for_test(&self) -> Vec<String> {
        self.delete_confirm.tunnel_names.clone()
    }
}

/// The first three names, with how many more there are, matching the groups
/// settings delete dialog.
fn summarize_names(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
    let more = names.len().saturating_sub(shown.len());
    if more > 0 {
        format!("{} (+{more})", shown.join(", "))
    } else {
        shown.join(", ")
    }
}
