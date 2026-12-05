//! The placeholders editor embedded in the saved-command form: one row per
//! `{{name}}` the command text carries.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_core::command_library::variables::{PLACEHOLDER_EXAMPLE, format_placeholder};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::super::dialog::{caption, field_error, hint, text_field, textarea_field};
use super::super::{CommandLibraryView, typography};
use super::editor_form::toggler;
use super::{
    variable_ask_id, variable_default_id, variable_label_id, variable_options_id,
    variable_required_id, variable_row_id, variable_type_id,
};

/// The placeholders the command carries, one row each.
pub(super) fn variables_section(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> Div {
    let theme = view.theme;
    let title = view.text(cx, keys::command_library::VARIABLES_TITLE);
    let hint_text = view.text_argument(
        cx,
        keys::command_library::VARIABLES_HINT,
        "example",
        ArgumentValue::Text(PLACEHOLDER_EXAMPLE),
    );
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(caption(theme, title))
        .child(hint(theme, hint_text));
    let names: Vec<String> = view
        .editor
        .as_ref()
        .map(|editor| {
            editor
                .variables
                .iter()
                .map(|variable| variable.name.clone())
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        let empty = view.text(cx, keys::command_library::VARIABLES_FILL_DESCRIPTION);
        section = section.child(hint(theme, empty));
    }
    for name in names {
        section = section.child(variable_row(view, cx, &name));
    }
    section
}

/// One placeholder's row: whether it is asked for, and its definition.
fn variable_row(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    name: &str,
) -> AnyElement {
    let theme = view.theme;
    let colors = theme.colors;
    let row_id = variable_row_id(name);
    let placeholder = format_placeholder(name);
    let Some(editor) = view.editor.as_ref() else {
        return div().into_any_element();
    };
    let enabled = !editor.literal_names.iter().any(|literal| literal == name);
    let settings = editor
        .variables
        .iter()
        .find(|variable| variable.name == name);
    let value_type = settings
        .map(|settings| settings.value_type.clone())
        .unwrap_or_else(|| "text".to_owned());
    let required = settings.is_none_or(|settings| settings.is_required);
    let ask_label = format_placeholder(name);
    let ask_hint = view.text(
        cx,
        if enabled {
            keys::command_library::VARIABLES_ASK_ON_INSERT
        } else {
            keys::command_library::VARIABLES_KEEP_LITERAL
        },
    );
    let ask = switch(
        variable_ask_id(name),
        SwitchState {
            checked: enabled,
            ..SwitchState::default()
        },
        theme,
        toggler(cx, {
            let name = name.to_owned();
            move |editor, checked| {
                if checked {
                    editor.literal_names.retain(|literal| literal != &name);
                } else if !editor.literal_names.contains(&name) {
                    editor.literal_names.push(name.clone());
                }
            }
        }),
    )
    .debug_selector({
        let id = variable_ask_id(name);
        move || id.clone()
    })
    .accessibility_label(ask_label);
    let header = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(ask)
        .child(badge(
            placeholder.clone(),
            BadgeVariant::Outline,
            theme,
            typography(),
        ))
        .child(hint(theme, ask_hint));
    if !enabled {
        return div()
            .id(row_id.clone())
            .debug_selector(move || row_id.clone())
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .child(header)
            .into_any_element();
    }
    let definition = variable_definition(view, cx, name, &value_type);
    let required_label = view.text(cx, keys::command_library::VARIABLES_REQUIRED);
    let required_switch = switch(
        variable_required_id(name),
        SwitchState {
            checked: required,
            ..SwitchState::default()
        },
        theme,
        toggler(cx, {
            let name = name.to_owned();
            move |editor, checked| {
                if let Some(settings) = editor
                    .variables
                    .iter_mut()
                    .find(|variable| variable.name == name)
                {
                    settings.is_required = checked;
                }
            }
        }),
    )
    .debug_selector({
        let id = variable_required_id(name);
        move || id.clone()
    });
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 0.8))
        .child(header.child(div().flex_1()))
        .child(definition)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(required_switch)
                .child(hint(theme, required_label)),
        )
        .into_any_element()
}

/// One value-type choice as a small chip.
fn type_chip(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    name: &str,
    current: &str,
    candidate: &'static str,
) -> Stateful<Div> {
    let theme = view.theme;
    let colors = theme.colors;
    let id = variable_type_id(name, candidate);
    let label = view.text(cx, value_type_key(candidate));
    let chosen = current == candidate;
    let variable = name.to_owned();
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.0))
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
            let Some(editor) = this.editor.as_mut() else {
                return;
            };
            if let Some(settings) = editor
                .variables
                .iter_mut()
                .find(|settings| settings.name.as_str() == variable.as_str())
            {
                settings.value_type = candidate.to_owned();
                cx.notify();
            }
        }))
        .child(label)
}

/// The catalogue key of one variable type's label.
fn value_type_key(value_type: &str) -> TranslationKey {
    match value_type {
        "number" => keys::command_library::VARIABLE_TYPE_NUMBER,
        "choice" => keys::command_library::VARIABLE_TYPE_CHOICE,
        "secret" => keys::command_library::VARIABLE_TYPE_SECRET,
        _ => keys::command_library::VARIABLE_TYPE_TEXT,
    }
}

/// The definition fields of one placeholder.
fn variable_definition(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    name: &str,
    value_type: &str,
) -> Div {
    let theme = view.theme;
    let Some(fields) = view
        .editor
        .as_ref()
        .and_then(|editor| editor.fields.get(name))
    else {
        return div();
    };
    let label_field = fields.label.clone();
    let options_field = fields.options.clone();
    let default_field = fields.default.clone();
    let label_label = view.text(cx, keys::command_library::VARIABLES_LABEL);
    let type_label = view.text(cx, keys::command_library::VARIABLES_TYPE);
    let options_label = view.text(cx, keys::command_library::VARIABLES_OPTIONS);
    let options_placeholder = view.text(cx, keys::command_library::VARIABLES_OPTIONS_PLACEHOLDER);
    let default_label = view.text(cx, keys::command_library::VARIABLES_DEFAULT_VALUE);
    let secret_hint = view.text(cx, keys::command_library::VARIABLES_SECRET_HINT);
    let error = view
        .editor
        .as_ref()
        .and_then(|editor| editor.variable_errors.get(name).cloned());
    let mut types = div().flex().flex_wrap().gap(px(4.0));
    for candidate in ["text", "number", "choice", "secret"] {
        types = types.child(type_chip(view, cx, name, value_type, candidate));
    }
    let mut row = div().flex().flex_col().gap(px(8.0));
    row = row
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, label_label))
                .child(
                    div()
                        .id(variable_label_id(name))
                        .debug_selector({
                            let id = variable_label_id(name);
                            move || id.clone()
                        })
                        .child(text_field(&label_field, theme, 30.0)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, type_label))
                .child(types),
        );
    if value_type == "choice" {
        row = row.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, options_label))
                .child(
                    div()
                        .id(variable_options_id(name))
                        .debug_selector({
                            let id = variable_options_id(name);
                            move || id.clone()
                        })
                        .child(textarea_field(&options_field, theme, 56.0)),
                )
                .child(hint(theme, options_placeholder)),
        );
    }
    if value_type == "secret" {
        row = row.child(hint(theme, secret_hint));
    } else {
        row = row.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, default_label))
                .child(
                    div()
                        .id(variable_default_id(name))
                        .debug_selector({
                            let id = variable_default_id(name);
                            move || id.clone()
                        })
                        .child(text_field(&default_field, theme, 30.0)),
                ),
        );
    }
    if let Some(error) = error {
        row = row.child(field_error(theme, error));
    }
    row
}
