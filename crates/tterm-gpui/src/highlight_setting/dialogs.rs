//! The modal layer above the Highlighting page: the set name prompt and the
//! two destructive confirmations.
//!
//! Each dialog traps focus and captures the keyboard, so Escape closes it and
//! Enter runs its primary button. A dialog stays open while a write is still
//! running, and a prompt refuses an empty name instead of closing.

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, Role, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::keyword_highlight::{
    MAX_HIGHLIGHT_SETS, add_highlight_set, delete_highlight_set, highlight_sets,
    restore_builtin_rules,
};
use tterm_terminal::keyword_highlight::HighlightSet;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::HighlightSetting;

pub(crate) const HIGHLIGHT_DIALOG_ID: &str = "highlight-dialog";
pub(crate) const HIGHLIGHT_DIALOG_TRAP_ID: &str = "highlight-dialog-trap";
pub(crate) const HIGHLIGHT_DIALOG_INPUT_ID: &str = "highlight-dialog-input";
pub(crate) const HIGHLIGHT_DIALOG_ACCEPT_ID: &str = "highlight-dialog-accept";
pub(crate) const HIGHLIGHT_DIALOG_CANCEL_ID: &str = "highlight-dialog-cancel";

const CARD_WIDTH: f32 = 420.0;
const CARD_MAX_HEIGHT: f32 = 560.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
}

/// The dialog that is open, if any.
pub(super) fn render(
    page: &mut HighlightSetting,
    _window: &Window,
    cx: &mut Context<HighlightSetting>,
) -> Option<AnyElement> {
    let dialog = page.dialog?;
    let theme = page.theme;
    let (title, description) = titles(page, dialog, cx);
    let mut body = div().flex().flex_col().gap(px(10.0));
    if dialog.is_name_prompt()
        && let Some(input) = page.dialog_input.clone()
    {
        body = body.child(
            text_input(
                &input,
                InputOptions {
                    theme: Some(theme),
                    height: 32.0,
                    ..InputOptions::default()
                },
            )
            .id(gpui_kit::ElementId::Name(HIGHLIGHT_DIALOG_INPUT_ID.into()))
            .debug_selector(|| HIGHLIGHT_DIALOG_INPUT_ID.to_string())
            .test_support(),
        );
    }
    let disabled = page.saving;
    let cancel_label = page.text(cx, keys::COMMON_CANCEL);
    let accept_label = page.text(cx, accept_key(dialog));
    let cancel = button(
        HIGHLIGHT_DIALOG_CANCEL_ID,
        cancel_label,
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| HIGHLIGHT_DIALOG_CANCEL_ID.to_string())
    .role(Role::Button)
    .on_click(cx.listener(|this, _, window, cx| {
        this.dismiss_dialog(window, cx);
    }))
    .test_support();
    let accept = button(
        HIGHLIGHT_DIALOG_ACCEPT_ID,
        accept_label,
        if dialog == HighlightDialog::DeleteSet {
            Variant::Destructive
        } else {
            Variant::Default
        },
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| HIGHLIGHT_DIALOG_ACCEPT_ID.to_string())
    .role(Role::Button)
    .on_click(cx.listener(|this, _, window, cx| this.accept_dialog(window, cx)))
    .test_support();
    let footer = div().flex().gap(px(8.0)).child(cancel).child(accept);
    let focus = page.dialog_focus.clone();
    Some(modal(
        theme,
        ModalParts {
            id: HIGHLIGHT_DIALOG_ID,
            trap_id: HIGHLIGHT_DIALOG_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        HighlightSetting::handle_dialog_key,
    ))
}

/// The title and description of one dialog.
fn titles(
    page: &HighlightSetting,
    dialog: HighlightDialog,
    cx: &Context<HighlightSetting>,
) -> (String, String) {
    match dialog {
        HighlightDialog::NewSet => (
            page.text(cx, keys::highlight::NEW_SET),
            page.text(cx, keys::highlight::SET_NAME),
        ),
        HighlightDialog::DuplicateSet => (
            page.text(cx, keys::highlight::DUPLICATE_SET),
            page.text(cx, keys::highlight::SET_NAME),
        ),
        HighlightDialog::RenameSet => (
            page.text(cx, keys::highlight::RENAME_SET),
            page.text(cx, keys::highlight::SET_NAME),
        ),
        HighlightDialog::DeleteSet => {
            let name = page.set_name(&page.editing_set(cx), cx);
            (
                page.text_argument(
                    cx,
                    keys::highlight::DELETE_SET_TITLE,
                    "name",
                    ArgumentValue::Text(&name),
                ),
                page.text(cx, keys::highlight::DELETE_SET_DESC),
            )
        }
        HighlightDialog::RestoreBuiltin => (
            page.text(cx, keys::highlight::RESTORE_BUILTIN_TITLE),
            page.text(cx, keys::highlight::RESTORE_BUILTIN_DESC),
        ),
    }
}

/// The label of one dialog's primary button.
fn accept_key(dialog: HighlightDialog) -> TranslationKey {
    match dialog {
        HighlightDialog::NewSet => keys::highlight::NEW_SET,
        HighlightDialog::DuplicateSet => keys::highlight::DUPLICATE_SET,
        HighlightDialog::RenameSet => keys::highlight::RENAME_SET,
        HighlightDialog::DeleteSet => keys::highlight::DELETE_SET,
        HighlightDialog::RestoreBuiltin => keys::highlight::RESTORE_BUILTIN,
    }
}

impl HighlightSetting {
    /// Opens the prompt for a new, empty set.
    pub(super) fn open_new_set_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sets = self.sets(cx);
        if sets.len() >= MAX_HIGHLIGHT_SETS || self.saving {
            return;
        }
        let count = sets.len() + 1;
        let name = self.text_argument(
            cx,
            keys::highlight::NEW_SET_NAME,
            "count",
            ArgumentValue::Number(count as f64),
        );
        self.show_name_dialog(HighlightDialog::NewSet, name, window, cx);
    }

    /// Opens the prompt for a copy of the editing set.
    pub(super) fn open_duplicate_set_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sets(cx).len() >= MAX_HIGHLIGHT_SETS || self.saving {
            return;
        }
        let source_name = self.set_name(&self.editing_set(cx), cx);
        let name = self.text_argument(
            cx,
            keys::highlight::COPY_NAME,
            "name",
            ArgumentValue::Text(&source_name),
        );
        self.show_name_dialog(HighlightDialog::DuplicateSet, name, window, cx);
    }

    /// Opens the prompt for the editing set's new name.
    pub(super) fn open_rename_set_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let name = self.set_name(&self.editing_set(cx), cx);
        self.show_name_dialog(HighlightDialog::RenameSet, name, window, cx);
    }

    /// Opens the confirmation for deleting the editing set.
    pub(super) fn open_delete_set_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sets(cx).len() <= 1 || self.saving {
            return;
        }
        self.dialog = Some(HighlightDialog::DeleteSet);
        self.error = None;
        self.dialog_focus.focus(window, cx);
        cx.notify();
    }

    /// Opens the confirmation for replacing the built-in set's rules.
    pub(super) fn open_restore_builtin_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing_set(cx).id != tterm_core::keyword_highlight::BUILTIN_HIGHLIGHT_SET_ID
            || self.saving
        {
            return;
        }
        self.dialog = Some(HighlightDialog::RestoreBuiltin);
        self.error = None;
        self.dialog_focus.focus(window, cx);
        cx.notify();
    }

    /// Shows a name prompt with `name` already in its field.
    fn show_name_dialog(
        &mut self,
        dialog: HighlightDialog,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.ensure_dialog_input(window, cx);
        input.update(cx, |state, cx| {
            state.set_value(name, window, cx);
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        self.dialog = Some(dialog);
        self.error = None;
        cx.notify();
    }

    /// The dialog's name field, created on first use.
    fn ensure_dialog_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.dialog_input {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(&input, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.input_subscriptions.push(subscription);
        self.dialog_input = Some(input.clone());
        input
    }

    /// Runs the open dialog's primary action.
    fn accept_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog else {
            return;
        };
        if self.saving {
            return;
        }
        match dialog {
            HighlightDialog::NewSet
            | HighlightDialog::DuplicateSet
            | HighlightDialog::RenameSet => {
                let name = self
                    .dialog_input
                    .as_ref()
                    .map(|input| input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() {
                    return;
                }
                match dialog {
                    HighlightDialog::NewSet => self.create_set(name, None, cx),
                    HighlightDialog::DuplicateSet => {
                        let source = self.editing_set(cx);
                        self.create_set(name, Some(&source), cx);
                    }
                    _ => {
                        let set_id = self.editing_set(cx).id;
                        self.edit_set(
                            &set_id,
                            |set| HighlightSet {
                                name: name.clone(),
                                ..set.clone()
                            },
                            cx,
                        );
                    }
                }
                self.close_dialog(window, cx);
            }
            HighlightDialog::DeleteSet => {
                self.delete_editing_set(cx);
                self.close_dialog(window, cx);
            }
            HighlightDialog::RestoreBuiltin => {
                let set_id = self.editing_set(cx).id;
                self.edit_set(&set_id, restore_builtin_rules, cx);
                self.close_dialog(window, cx);
            }
        }
    }

    /// Adds a set, optionally copying `source`'s rules, and edits the new set.
    fn create_set(&mut self, name: String, source: Option<&HighlightSet>, cx: &mut Context<Self>) {
        let current = self.highlight(cx);
        let Some((config, id)) = add_highlight_set(&current, name, source) else {
            return;
        };
        self.editing_set_id = id;
        self.selected_rule_id = None;
        self.pattern_synced = None;
        self.selection_synced = None;
        self.apply_config(config, cx);
    }

    /// Removes the editing set and edits the next one that remains.
    fn delete_editing_set(&mut self, cx: &mut Context<Self>) {
        let editing_id = self.editing_set(cx).id;
        let next = delete_highlight_set(&self.highlight(cx), &editing_id);
        let remaining = highlight_sets(&next);
        self.editing_set_id = remaining
            .iter()
            .find(|set| set.id != editing_id)
            .map_or_else(|| next.default_set.clone(), |set| set.id.clone());
        self.selected_rule_id = None;
        self.pattern_synced = None;
        self.selection_synced = None;
        self.apply_config(next, cx);
    }

    /// Closes the dialog, drops its field and returns focus to the toolbar that
    /// opened it.
    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.dialog_input = None;
        self.sets_focus.focus(window, cx);
        cx.notify();
    }

    /// Escape closes the dialog, Enter runs its primary button.
    fn handle_dialog_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_dialog(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.accept_dialog(window, cx);
            }
            _ => {}
        }
    }
}

/// Draws the scrim and a centred card, trapping focus and keyboard shortcuts.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<HighlightSetting>,
    on_key: fn(&mut HighlightSetting, &KeyDownEvent, &mut Window, &mut Context<HighlightSetting>),
) -> AnyElement {
    let colors = theme.colors;
    let id = parts.id;
    let title = parts.title;
    let description = parts.description;
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_h(px(CARD_MAX_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(20.0))
                .py(px(16.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(20.0))
                        .font_weight(gpui_kit::FontWeight(600.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(20.0))
                .py(px(16.0))
                .child(parts.body),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .px(px(20.0))
                .py(px(12.0))
                .border_t(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(parts.footer),
        )
        .test_support();
    let trapped = card.focus_trap(parts.trap_id, parts.focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx);
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(trapped),
        )
        .into_any_element()
}

/// A modal the page renders above its sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HighlightDialog {
    /// Prompt for the name of a new, empty set.
    NewSet,
    /// Prompt for the name of a copy of the editing set.
    DuplicateSet,
    /// Prompt for the editing set's new name.
    RenameSet,
    /// Confirm deleting the editing set.
    DeleteSet,
    /// Confirm replacing the built-in set's rules.
    RestoreBuiltin,
}

impl HighlightDialog {
    /// Whether the dialog is a name prompt rather than a confirmation.
    fn is_name_prompt(self) -> bool {
        matches!(self, Self::NewSet | Self::DuplicateSet | Self::RenameSet)
    }
}
