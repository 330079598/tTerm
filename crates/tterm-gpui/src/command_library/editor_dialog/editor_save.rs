//! Saving the saved-command form through the library's backend.

use std::collections::BTreeMap;

use gpui_kit::{Context, Window};
use tterm_core::command_library::models::{CommandVariable, SaveCommandInput};
use tterm_core::command_library::variables::parse_choice_options_text;
use tterm_core::i18n::keys;
use tterm_ui::components::toast::ToastVariant;

use super::super::{CommandLibraryView, data};

/// Validates the form, then saves it through the library's backend.
pub(super) fn submit(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    let Some((name, command_text, description, tag_draft)) = view.editor.as_ref().map(|editor| {
        (
            editor.name.read(cx).value().trim().to_string(),
            editor.command.read(cx).value().to_string(),
            editor.description.read(cx).value().trim().to_string(),
            editor.tag_input.read(cx).value().to_string(),
        )
    }) else {
        return;
    };
    if name.is_empty() || command_text.trim().is_empty() {
        if let Some(editor) = view.editor.as_mut() {
            editor.name_error = name.is_empty();
            editor.command_error = command_text.trim().is_empty();
        }
        cx.notify();
        return;
    }
    let option_error = view.text(cx, keys::command_library::VARIABLE_ERROR_OPTIONS);
    let number_error = view.text(cx, keys::command_library::VARIABLE_ERROR_NUMBER);
    let Some(editor) = view.editor.as_ref() else {
        return;
    };
    let mut variables = Vec::new();
    let mut errors: BTreeMap<String, String> = BTreeMap::new();
    for (position, settings) in editor.variables.iter().enumerate() {
        if editor
            .literal_names
            .iter()
            .any(|literal| literal == &settings.name)
        {
            continue;
        }
        let Some(fields) = editor.fields.get(&settings.name) else {
            continue;
        };
        let label = fields.label.read(cx).value().trim().to_string();
        let options_text = fields.options.read(cx).value().to_string();
        let default_value = fields.default.read(cx).value().trim().to_string();
        let options = if settings.value_type == "choice" {
            parse_choice_options_text(&options_text)
        } else {
            Vec::new()
        };
        if settings.value_type == "choice" && options.is_empty() {
            errors.insert(settings.name.clone(), option_error.clone());
            continue;
        }
        if settings.value_type == "number"
            && !default_value.is_empty()
            && !is_number(&default_value)
        {
            errors.insert(settings.name.clone(), number_error.clone());
            continue;
        }
        let invalid_choice = settings.value_type == "choice" && !options.contains(&default_value);
        let default_value =
            if settings.value_type == "secret" || default_value.is_empty() || invalid_choice {
                None
            } else {
                Some(default_value)
            };
        variables.push(CommandVariable {
            name: settings.name.clone(),
            label: if label.is_empty() {
                settings.name.clone()
            } else {
                label
            },
            value_type: settings.value_type.clone(),
            default_value,
            options_json: (settings.value_type == "choice")
                .then(|| serde_json::to_string(&options).ok())
                .flatten(),
            is_required: settings.is_required,
            position: position as i64,
        });
    }
    let (command_id, scope_type, scope_id, is_favorite, confirm_before_run, mcp_enabled, tags) = (
        editor.command_id.clone(),
        editor.scope_type.clone(),
        editor.scope_id.clone(),
        editor.is_favorite,
        editor.confirm_before_run,
        editor.mcp_enabled,
        data::add_command_tags(&editor.tags, &tag_draft),
    );
    if !errors.is_empty() {
        if let Some(editor) = view.editor.as_mut() {
            editor.variable_errors = errors;
        }
        cx.notify();
        return;
    }
    let input = SaveCommandInput {
        id: command_id.clone(),
        name,
        command_text,
        description,
        tags,
        scope_type: scope_type.clone(),
        scope_id: (scope_type == "profile").then_some(scope_id).flatten(),
        is_favorite,
        confirm_before_run: Some(confirm_before_run),
        variables: Some(variables),
    };
    if let Some(editor) = view.editor.as_mut() {
        editor.saving = true;
        editor.backend_error = None;
    }
    match view.backend.save_command(input) {
        Ok(saved) => {
            if let Err(error) = view.backend.set_mcp_enabled_snippet(&saved.id, mcp_enabled) {
                fail_mcp_mark(view, &saved, error, cx);
                return;
            }
            view.mcp_enabled_snippets.retain(|id| id != &saved.id);
            if mcp_enabled {
                view.mcp_enabled_snippets.push(saved.id.clone());
            }
            data::apply_saved_command(&mut view.commands, saved.clone());
            view.selected_saved = Some(saved.id.clone());
            view.selected_recent = None;
            view.clamp_selection();
            let message = if command_id.is_some() {
                keys::command_library::MESSAGE_UPDATED
            } else {
                keys::command_library::MESSAGE_CREATED
            };
            view.toast(ToastVariant::Default, message, None, cx);
            view.editor = None;
            view.focus_search(window, cx);
        }
        Err(error) => {
            if let Some(editor) = view.editor.as_mut() {
                editor.saving = false;
                editor.backend_error = Some(error.clone());
            }
            view.toast(
                ToastVariant::Destructive,
                keys::command_library::MESSAGE_SAVE_FAILED,
                Some(error),
                cx,
            );
        }
    }
    cx.notify();
}

fn fail_mcp_mark(
    view: &mut CommandLibraryView,
    saved: &tterm_core::command_library::models::SavedCommand,
    error: String,
    cx: &mut Context<CommandLibraryView>,
) {
    data::apply_saved_command(&mut view.commands, saved.clone());
    if let Some(editor) = view.editor.as_mut() {
        editor.command_id = Some(saved.id.clone());
        editor.saving = false;
        editor.backend_error = Some(error.clone());
    }
    view.toast(
        ToastVariant::Destructive,
        keys::command_library::MESSAGE_SAVE_FAILED,
        Some(error),
        cx,
    );
    cx.notify();
}

/// Whether `value` parses as a finite number the way the default field reads
/// it.
fn is_number(value: &str) -> bool {
    value.trim().parse::<f64>().is_ok_and(f64::is_finite)
}
