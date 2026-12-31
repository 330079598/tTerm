//! The tag manager: the tag catalog, a field that adds a tag or renames the
//! one being edited, and a delete button per row.
//!
//! Renaming and deleting rewrite the tag on every command that carried it, so
//! the dialog reads the commands again after either and the list behind it
//! shows the new tags.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, KeyDownEvent, Role, Stateful, Subscription, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PENCIL, PLUS, TRASH_2, X};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;

use super::CommandLibraryView;
use super::dialog::{ModalParts, field_error, hint, modal, text_field};

pub(super) const TAG_MANAGER_ID: &str = "command-library-tag-manager";
const TAG_MANAGER_TRAP_ID: &str = "command-library-tag-manager-trap";
pub(super) const TAG_MANAGER_INPUT_ID: &str = "command-library-tag-manager-input";
pub(super) const TAG_MANAGER_SAVE_ID: &str = "command-library-tag-manager-save";
pub(super) const TAG_MANAGER_CANCEL_EDIT_ID: &str = "command-library-tag-manager-cancel-edit";
pub(super) const TAG_MANAGER_ERROR_ID: &str = "command-library-tag-manager-error";
pub(super) const TAG_MANAGER_EMPTY_ID: &str = "command-library-tag-manager-empty";

/// The selector of one tag's row.
pub(super) fn tag_row_id(tag: &str) -> String {
    format!("command-library-tag-row-{}", tag.to_lowercase())
}

/// The selector of one tag's rename button.
pub(super) fn tag_rename_id(tag: &str) -> String {
    format!("command-library-tag-rename-{}", tag.to_lowercase())
}

/// The selector of one tag's delete button.
pub(super) fn tag_delete_id(tag: &str) -> String {
    format!("command-library-tag-delete-{}", tag.to_lowercase())
}

/// The open tag manager.
pub(super) struct TagManagerState {
    input: Entity<InputState>,
    editing: Option<String>,
    pending: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl TagManagerState {
    /// Opens the manager with an empty field.
    pub(super) fn new(window: &mut Window, cx: &mut Context<CommandLibraryView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => commit(this, window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            });
        input.update(cx, |state, cx| state.focus(window, cx));
        Self {
            input,
            editing: None,
            pending: false,
            error: None,
            _subscriptions: vec![subscription],
        }
    }
}

/// Renders the open tag manager, if any.
pub(super) fn render(
    view: &mut CommandLibraryView,
    _window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) -> Option<AnyElement> {
    view.tag_manager.as_ref()?;
    let theme = view.theme;
    let title = view.text(cx, keys::command_library::TAGS_TITLE);
    let description = view.text(cx, keys::command_library::TAGS_DESCRIPTION);
    let body = body(view, cx);
    let close = button(
        TAG_MANAGER_CANCEL_EDIT_ID,
        view.text(cx, keys::COMMON_CLOSE),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| TAG_MANAGER_CANCEL_EDIT_ID.to_string())
    .on_click(cx.listener(|this, _, window, cx| {
        this.tag_manager = None;
        this.focus_search(window, cx);
        cx.notify();
    }));
    let footer = div().flex().gap(px(8.0)).child(close);
    let mut parts = ModalParts::new(
        TAG_MANAGER_ID,
        TAG_MANAGER_TRAP_ID,
        title,
        body,
        footer,
        &view.dialog_focus,
    );
    parts.description = Some(description);
    parts.width = 460.0;
    parts.max_height = 560.0;
    Some(modal(
        theme,
        parts,
        cx,
        |this: &mut CommandLibraryView, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                this.tag_manager = None;
                this.focus_search(window, cx);
                cx.notify();
            }
        },
    ))
}

/// The add-or-rename field and the tag rows.
fn body(view: &mut CommandLibraryView, cx: &mut Context<CommandLibraryView>) -> AnyElement {
    let theme = view.theme;
    let colors = theme.colors;
    let (input, editing, pending, error) = {
        let Some(state) = view.tag_manager.as_ref() else {
            return div().into_any_element();
        };
        (
            state.input.clone(),
            state.editing.clone(),
            state.pending,
            state.error.clone(),
        )
    };
    let draft = input.read(cx).value().trim().to_string();
    let placeholder = view.text(
        cx,
        if editing.is_some() {
            keys::command_library::TAGS_RENAME_PLACEHOLDER
        } else {
            keys::command_library::TAGS_ADD_PLACEHOLDER
        },
    );
    let action_label = view.text(
        cx,
        if editing.is_some() {
            keys::COMMON_SAVE
        } else {
            keys::command_library::TAGS_ADD
        },
    );
    let cancel_label = view.text(cx, keys::COMMON_CANCEL);
    let section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id(TAG_MANAGER_INPUT_ID)
                        .debug_selector(|| TAG_MANAGER_INPUT_ID.to_string())
                        .flex_1()
                        .min_w(px(0.0))
                        .aria_label(placeholder.clone())
                        .child(text_field(&input, theme, 32.0)),
                )
                .child(
                    button(
                        TAG_MANAGER_SAVE_ID,
                        "",
                        Variant::Default,
                        ButtonSize::Sm,
                        ButtonState {
                            disabled: draft.is_empty() || pending,
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| TAG_MANAGER_SAVE_ID.to_string())
                    .on_click(cx.listener(|this, _, window, cx| commit(this, window, cx)))
                    .action_icon_if(
                        !draft.is_empty() && !pending,
                        if editing.is_some() { PENCIL } else { PLUS },
                        hsla(theme.colors.primary_foreground, 1.0),
                        12.0,
                    )
                    .child(action_label),
                )
                .children(editing.is_some().then(|| {
                    button(
                        "command-library-tag-manager-cancel",
                        "",
                        Variant::Ghost,
                        ButtonSize::Sm,
                        ButtonState::default(),
                        theme,
                    )
                    .debug_selector(|| "command-library-tag-manager-cancel".to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(state) = this.tag_manager.as_mut() {
                            state.editing = None;
                            state.error = None;
                            let input = state.input.clone();
                            input
                                .update(cx, |state, cx| state.set_value(String::new(), window, cx));
                        }
                        cx.notify();
                    }))
                    .action_icon(X, hsla(theme.colors.muted_foreground, 1.0), 12.0)
                    .child(cancel_label)
                })),
        )
        .children(error.map(|error| {
            div()
                .id(TAG_MANAGER_ERROR_ID)
                .debug_selector(|| TAG_MANAGER_ERROR_ID.to_string())
                .child(field_error(theme, error))
        }));
    if view.tags.is_empty() {
        return section
            .child(
                div()
                    .id(TAG_MANAGER_EMPTY_ID)
                    .debug_selector(|| TAG_MANAGER_EMPTY_ID.to_string())
                    .py(px(24.0))
                    .child(hint(
                        theme,
                        view.text(cx, keys::command_library::TAGS_EMPTY),
                    )),
            )
            .into_any_element();
    }
    let tags = view.tags.clone();
    let mut rows = div()
        .flex()
        .flex_col()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 0.8));
    for tag in tags {
        rows = rows.child(tag_row(view, cx, &tag, pending));
    }
    section.child(rows).into_any_element()
}

/// One tag's row with its rename and delete buttons.
fn tag_row(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    tag: &str,
    pending: bool,
) -> Stateful<gpui_kit::Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let row = tag_row_id(tag);
    let rename = tag_rename_id(tag);
    let delete = tag_delete_id(tag);
    let rename_label = view.text_argument(
        cx,
        keys::command_library::TAGS_RENAME,
        "tag",
        tterm_core::i18n::translate::ArgumentValue::Text(tag),
    );
    let delete_label = view.text_argument(
        cx,
        keys::command_library::TAGS_DELETE,
        "tag",
        tterm_core::i18n::translate::ArgumentValue::Text(tag),
    );
    let editing = tag.to_owned();
    let deleting = tag.to_owned();
    div()
        .id(row.clone())
        .debug_selector(move || row.clone())
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(10.0))
        .py(px(6.0))
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 0.6))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(tag.to_owned()),
        )
        .child(
            div()
                .id(rename.clone())
                .debug_selector(move || rename.clone())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(rename_label)
                .when(!pending, |this| {
                    this.on_click(cx.listener(move |this, _, window, cx| {
                        start_rename(this, &editing, window, cx);
                    }))
                })
                .action_icon_if(!pending, PENCIL, hsla(colors.muted_foreground, 1.0), 12.0),
        )
        .child(
            div()
                .id(delete.clone())
                .debug_selector(move || delete.clone())
                .flex()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(delete_label)
                .when(!pending, |this| {
                    this.on_click(cx.listener(move |this, _, _, cx| {
                        remove(this, &deleting, cx);
                    }))
                })
                .action_icon_if(!pending, TRASH_2, hsla(colors.destructive, 1.0), 12.0),
        )
}

/// Puts the tag in the field for renaming.
fn start_rename(
    view: &mut CommandLibraryView,
    tag: &str,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    if let Some(state) = view.tag_manager.as_mut() {
        state.editing = Some(tag.to_owned());
        state.error = None;
        let input = state.input.clone();
        let value = tag.to_owned();
        input.update(cx, |state, cx| state.set_value(value, window, cx));
    }
    cx.notify();
}

/// Creates the tag in the field, or renames the one being edited.
fn commit(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    if view.tag_manager.as_ref().is_some_and(|state| state.pending) {
        return;
    }
    let Some((draft, editing)) = view.tag_manager.as_ref().map(|state| {
        (
            state.input.read(cx).value().trim().to_string(),
            state.editing.clone(),
        )
    }) else {
        return;
    };
    if draft.is_empty() {
        return;
    }
    if let Some(state) = view.tag_manager.as_mut() {
        state.pending = true;
        state.error = None;
    }
    let result = match editing {
        Some(old) => match view.backend.rename_tag(&old, &draft) {
            Ok(tags) => {
                view.tags = tags;
                Ok(true)
            }
            Err(error) => Err(error),
        },
        None => view.backend.create_tag(&draft).map(|_| false),
    };
    match result {
        Ok(renamed) => {
            if !renamed {
                match view.backend.list_tags() {
                    Ok(tags) => view.tags = tags,
                    Err(error) => {
                        set_error(view, error);
                        cx.notify();
                        return;
                    }
                }
            }
            if renamed {
                reload_commands(view, cx);
            }
            if let Some(state) = view.tag_manager.as_mut() {
                state.editing = None;
                state.pending = false;
                let input = state.input.clone();
                input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
            }
        }
        Err(error) => {
            set_error(view, error.clone());
            view.toast(
                ToastVariant::Destructive,
                keys::command_library::TAGS_SAVE_FAILED,
                Some(error),
                cx,
            );
        }
    }
    cx.notify();
}

/// Deletes a tag from the catalog and from the commands that carry it.
fn remove(view: &mut CommandLibraryView, tag: &str, cx: &mut Context<CommandLibraryView>) {
    if view.tag_manager.as_ref().is_some_and(|state| state.pending) {
        return;
    }
    if let Some(state) = view.tag_manager.as_mut() {
        state.pending = true;
        state.error = None;
    }
    match view.backend.delete_tag(tag) {
        Ok(tags) => {
            view.tags = tags;
            reload_commands(view, cx);
            if let Some(state) = view.tag_manager.as_mut() {
                state.pending = false;
            }
        }
        Err(error) => {
            set_error(view, error.clone());
            view.toast(
                ToastVariant::Destructive,
                keys::command_library::TAGS_DELETE_FAILED,
                Some(error),
                cx,
            );
        }
    }
    cx.notify();
}

/// Reads the commands again after a rename or delete changed their tags.
fn reload_commands(view: &mut CommandLibraryView, cx: &mut Context<CommandLibraryView>) {
    match view.backend.list_commands() {
        Ok(commands) => view.commands = commands,
        Err(error) => set_error(view, error),
    }
    view.clamp_selection();
    cx.notify();
}

/// Records a tag-manager failure on the dialog.
fn set_error(view: &mut CommandLibraryView, error: String) {
    if let Some(state) = view.tag_manager.as_mut() {
        state.pending = false;
        state.error = Some(error);
    }
}
