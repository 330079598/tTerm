//! The tags, scope and switches of the saved-command form.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PLUS, X};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::super::dialog::{caption, hint, text_field};
use super::super::{CommandLibraryView, data};
use super::{
    EDITOR_MCP_ID, EDITOR_TAG_ADD_ID, EDITOR_TAG_INPUT_ID, EditorState, editor_tag_add_id,
    editor_tag_remove_id,
};

/// The tags the command carries, the draft field and the tags in use.
pub(super) fn tags_section(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let Some(editor) = view.editor.as_ref() else {
        return div();
    };
    let tags = editor.tags.clone();
    let tag_input = editor.tag_input.clone();
    let tag_draft = tag_input.read(cx).value().trim().to_string();
    let title = view.text(cx, keys::command_library::FORM_TAGS);
    let add_label = view.text(cx, keys::command_library::FORM_ADD_TAG);
    let available_label = view.text(cx, keys::command_library::FORM_AVAILABLE_TAGS);
    let hint_text = view.text(cx, keys::command_library::FORM_TAGS_HINT);
    let available: Vec<String> = view
        .tags
        .iter()
        .filter(|tag| {
            !tags
                .iter()
                .any(|chosen| chosen.to_lowercase() == tag.to_lowercase())
        })
        .cloned()
        .collect();
    let mut chips = div().flex().flex_wrap().gap(px(4.0));
    for tag in &tags {
        let row_id = editor_tag_remove_id(tag);
        let value = tag.clone();
        chips = chips.child(
            div()
                .id(row_id.clone())
                .debug_selector(move || row_id.clone())
                .flex()
                .items_center()
                .gap(px(4.0))
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.secondary, 1.0))
                .text_size(px(11.0))
                .cursor_pointer()
                .role(Role::Button)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = this.editor.as_mut() {
                        editor.tags = data::remove_command_tag(&editor.tags, &value);
                    }
                    cx.notify();
                }))
                .child(tag.clone())
                .action_icon(X, hsla(colors.muted_foreground, 1.0), 10.0),
        );
    }
    let mut available_rows = div().flex().flex_wrap().gap(px(4.0));
    for tag in &available {
        let row_id = editor_tag_add_id(tag);
        let value = tag.clone();
        available_rows = available_rows.child(
            div()
                .id(row_id.clone())
                .debug_selector(move || row_id.clone())
                .flex()
                .items_center()
                .gap(px(2.0))
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .text_size(px(11.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .cursor_pointer()
                .role(Role::Button)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = this.editor.as_mut() {
                        editor.tags = data::add_command_tags(&editor.tags, &value);
                    }
                    cx.notify();
                }))
                .action_icon(PLUS, hsla(colors.muted_foreground, 1.0), 10.0)
                .child(tag.clone()),
        );
    }
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(caption(theme, title))
        .children((!tags.is_empty()).then_some(chips))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id(EDITOR_TAG_INPUT_ID)
                        .debug_selector(|| EDITOR_TAG_INPUT_ID.to_string())
                        .flex_1()
                        .min_w(px(0.0))
                        .child(text_field(&tag_input, theme, 30.0)),
                )
                .child(
                    button(
                        EDITOR_TAG_ADD_ID,
                        "",
                        Variant::Outline,
                        ButtonSize::Xs,
                        ButtonState {
                            disabled: tag_draft.is_empty(),
                            ..ButtonState::default()
                        },
                        theme,
                    )
                    .debug_selector(|| EDITOR_TAG_ADD_ID.to_string())
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(editor) = this.editor.as_mut() else {
                            return;
                        };
                        let value = editor.tag_input.read(cx).value().to_string();
                        editor.tags = data::add_command_tags(&editor.tags, &value);
                        let input = editor.tag_input.clone();
                        input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                        cx.notify();
                    }))
                    .child(add_label),
                ),
        );
    if !available.is_empty() {
        section = section.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(hint(theme, available_label))
                .child(available_rows),
        );
    }
    section.child(hint(theme, hint_text))
}

/// The global/profile scope choice.
pub(super) fn scope_section(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let theme = view.theme;
    let colors = theme.colors;
    let Some(editor) = view.editor.as_ref() else {
        return div();
    };
    let scope_type = editor.scope_type.clone();
    let scope_id = editor.scope_id.clone();
    let profile = view.active_profile.clone();
    let scope_label = view.text(cx, keys::command_library::FORM_SCOPE);
    let global_label = view.text(cx, keys::command_library::SCOPE_GLOBAL);
    let profile_chosen = scope_type == "profile";
    // An existing command can keep its profile scope after that connection
    // stopped being the active one, so the choice stays visible with the
    // saved-connection label until the user switches it to global.
    if profile.is_none() && !profile_chosen {
        return div();
    }
    let active_name = match &profile {
        Some(active) if !profile_chosen || scope_id.as_deref() == Some(active.id.as_str()) => {
            Some(active.name.clone())
        }
        _ => None,
    };
    let connection_label = match active_name {
        Some(name) => view.text_argument(
            cx,
            keys::command_library::SCOPE_CONNECTION,
            "name",
            ArgumentValue::Text(&name),
        ),
        None => view.text(cx, keys::command_library::FORM_SAVED_CONNECTION),
    };
    let profile_id = scope_id.or_else(|| profile.map(|profile| profile.id));
    let mut chips = div().flex().gap(px(4.0));
    for (chosen, label, value, id, profile_scope) in [
        (
            !profile_chosen,
            global_label,
            None,
            "command-library-editor-scope-global",
            false,
        ),
        (
            profile_chosen,
            connection_label,
            profile_id,
            "command-library-editor-scope-profile",
            true,
        ),
    ] {
        chips = chips.child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(4.0))
                .border(px(1.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .text_size(px(11.0))
                .when(chosen, |this| {
                    this.border_color(hsla(colors.primary, 1.0))
                        .bg(hsla(colors.primary, 0.12))
                        .text_color(hsla(colors.primary, 1.0))
                })
                .when(!chosen, |this| {
                    this.border_color(hsla(colors.border, 1.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = this.editor.as_mut() {
                        editor.scope_type = if profile_scope {
                            "profile".to_owned()
                        } else {
                            "global".to_owned()
                        };
                        editor.scope_id = if profile_scope { value.clone() } else { None };
                        cx.notify();
                    }
                }))
                .child(label),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(caption(theme, scope_label))
        .child(chips)
}

/// The favorite and confirmation-before-run switches.
pub(super) fn switches_section(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let Some(editor) = view.editor.as_ref() else {
        return div();
    };
    let is_favorite = editor.is_favorite;
    let confirm_before_run = editor.confirm_before_run;
    let favorite_label = view.text(cx, keys::command_library::FORM_FAVORITE);
    let favorite_hint = view.text(cx, keys::command_library::FORM_FAVORITE_HINT);
    let confirm_label = view.text(cx, keys::command_library::FORM_CONFIRM_BEFORE_RUN);
    let confirm_hint = view.text(cx, keys::command_library::FORM_CONFIRM_BEFORE_RUN_HINT);
    let mcp_enabled = editor.mcp_enabled;
    let mcp_label = view.text(cx, keys::command_library::FORM_MCP_ENABLED);
    let mcp_hint = view.text(cx, keys::command_library::FORM_MCP_ENABLED_HINT);
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(switch_row(
            view,
            cx,
            "command-library-editor-favorite",
            favorite_label,
            favorite_hint,
            is_favorite,
            |editor, checked| editor.is_favorite = checked,
        ))
        .child(switch_row(
            view,
            cx,
            "command-library-editor-confirm",
            confirm_label,
            confirm_hint,
            confirm_before_run,
            |editor, checked| editor.confirm_before_run = checked,
        ))
        .child(switch_row(
            view,
            cx,
            EDITOR_MCP_ID,
            mcp_label,
            mcp_hint,
            mcp_enabled,
            |editor, checked| editor.mcp_enabled = checked,
        ))
}

/// One switch with its caption and hint.
fn switch_row(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    id: &'static str,
    label: String,
    hint_text: String,
    checked: bool,
    apply: fn(&mut EditorState, bool),
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 0.7))
        .px(px(8.0))
        .py(px(6.0))
        .child(switch(
            id,
            SwitchState {
                checked,
                ..SwitchState::default()
            },
            theme,
            toggler(cx, apply),
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(caption(theme, label))
                .child(hint(theme, hint_text)),
        )
}

/// A switch callback that edits the open editor through the view.
pub(super) fn toggler(
    cx: &mut Context<CommandLibraryView>,
    apply: impl Fn(&mut EditorState, bool) + 'static,
) -> impl Fn(bool, &gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static {
    let entity = cx.entity().downgrade();
    move |checked, _, _, app| {
        let _ = entity.update(app, |this, cx| {
            if let Some(editor) = this.editor.as_mut() {
                apply(editor, checked);
            }
            cx.notify();
        });
    }
}
