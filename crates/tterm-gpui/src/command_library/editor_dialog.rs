//! The saved-command editor: the name, the command, the tags, the scope and
//! the placeholders the command asks for.
//!
//! The editor mirrors `src/components/CommandLibrary/CommandEditorDialog.tsx`
//! and `src/components/CommandVariablesEditor.tsx`: every placeholder found in
//! the command becomes a variable definition unless it is marked literal, and
//! the definition carries a label, a type, its options and a default. Saving
//! writes through the library's backend and reports the library's toast.

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, KeyDownEvent, Subscription, Window, div, px};
use tterm_core::command_library::models::{CommandVariable, SavedCommand};
use tterm_core::command_library::recent::CommandDraft;
use tterm_core::command_library::variables::{extract_placeholder_names, parse_choice_options};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use self::editor_form::{scope_section, switches_section, tags_section};
use self::editor_save::submit;
use self::editor_variables::variables_section;
use super::dialog::{ModalParts, caption, field_error, hint, modal, text_field, textarea_field};
use super::{ActiveProfile, CommandLibraryView, data};

mod editor_form;
mod editor_save;
mod editor_variables;

pub(super) const EDITOR_ID: &str = "command-library-editor";
const EDITOR_TRAP_ID: &str = "command-library-editor-trap";
pub(crate) const EDITOR_NAME_ID: &str = "command-library-editor-name";
pub(crate) const EDITOR_COMMAND_ID: &str = "command-library-editor-command";
pub(super) const EDITOR_DESCRIPTION_ID: &str = "command-library-editor-description";
pub(super) const EDITOR_TAG_INPUT_ID: &str = "command-library-editor-tag-input";
pub(super) const EDITOR_TAG_ADD_ID: &str = "command-library-editor-tag-add";
pub(crate) const EDITOR_SAVE_ID: &str = "command-library-editor-save";
pub(crate) const EDITOR_MCP_ID: &str = "command-library-editor-mcp";
pub(super) const EDITOR_CANCEL_ID: &str = "command-library-editor-cancel";
pub(super) const EDITOR_ERROR_ID: &str = "command-library-editor-error";

/// The selector of one placeholder row in the variables editor.
pub(super) fn variable_row_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}")
}

/// The selector of one placeholder's "ask for a value" switch.
pub(super) fn variable_ask_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}-ask")
}

/// The selector of one variable's type button.
pub(super) fn variable_type_id(name: &str, value_type: &str) -> String {
    format!("command-library-editor-variable-{name}-type-{value_type}")
}

/// The selector of one variable's label field.
pub(super) fn variable_label_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}-label")
}

/// The selector of one variable's options field.
pub(super) fn variable_options_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}-options")
}

/// The selector of one variable's default field.
pub(super) fn variable_default_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}-default")
}

/// The selector of one variable's required switch.
pub(super) fn variable_required_id(name: &str) -> String {
    format!("command-library-editor-variable-{name}-required")
}

/// The selector of one selected tag's remove button.
pub(super) fn editor_tag_remove_id(tag: &str) -> String {
    format!("command-library-editor-tag-{}", tag.to_lowercase())
}

/// The selector of one available tag's button.
pub(super) fn editor_tag_add_id(tag: &str) -> String {
    format!("command-library-editor-available-{}", tag.to_lowercase())
}

/// The fields a saved command's editor starts from.
struct EditorSource {
    id: Option<String>,
    name: String,
    command_text: String,
    description: String,
    tags: Vec<String>,
    scope_type: String,
    scope_id: Option<String>,
    is_favorite: bool,
    confirm_before_run: bool,
    mcp_enabled: bool,
    variables: Vec<CommandVariable>,
}

impl EditorSource {
    fn empty(profile: Option<&ActiveProfile>) -> Self {
        Self {
            id: None,
            name: String::new(),
            command_text: String::new(),
            description: String::new(),
            tags: Vec::new(),
            scope_type: "global".to_owned(),
            scope_id: profile.map(|profile| profile.id.clone()),
            is_favorite: false,
            confirm_before_run: false,
            mcp_enabled: false,
            variables: Vec::new(),
        }
    }

    fn from_command(command: &SavedCommand, mcp_enabled: bool) -> Self {
        Self {
            id: Some(command.id.clone()),
            name: command.name.clone(),
            command_text: command.command_text.clone(),
            description: command.description.clone(),
            tags: command.tags.clone(),
            scope_type: command.scope_type.clone(),
            scope_id: command.scope_id.clone(),
            is_favorite: command.is_favorite,
            confirm_before_run: command.confirm_before_run,
            mcp_enabled,
            variables: command.variables.clone(),
        }
    }

    fn from_draft(draft: &CommandDraft) -> Self {
        Self {
            id: None,
            name: draft.name.clone(),
            command_text: draft.command_text.clone(),
            description: draft.description.clone(),
            tags: draft.tags.clone(),
            scope_type: draft.scope_type.clone(),
            scope_id: draft.scope_id.clone(),
            is_favorite: draft.is_favorite,
            confirm_before_run: false,
            mcp_enabled: false,
            variables: Vec::new(),
        }
    }
}

/// One placeholder's settings that are not typed into a field.
pub(super) struct VariableSettings {
    pub(super) name: String,
    pub(super) value_type: String,
    pub(super) is_required: bool,
}

/// The fields of one placeholder.
pub(super) struct VariableFields {
    pub(super) label: Entity<InputState>,
    pub(super) options: Entity<TextareaState>,
    pub(super) default: Entity<InputState>,
}

/// The open editor.
pub(super) struct EditorState {
    pub(super) command_id: Option<String>,
    pub(super) name: Entity<InputState>,
    pub(super) command: Entity<TextareaState>,
    pub(super) description: Entity<TextareaState>,
    pub(super) tag_input: Entity<InputState>,
    pub(super) tags: Vec<String>,
    pub(super) scope_type: String,
    pub(super) scope_id: Option<String>,
    pub(super) is_favorite: bool,
    pub(super) confirm_before_run: bool,
    pub(super) mcp_enabled: bool,
    pub(super) command_value: String,
    pub(super) variables: Vec<VariableSettings>,
    pub(super) literal_names: Vec<String>,
    pub(super) fields: BTreeMap<String, VariableFields>,
    pub(super) name_error: bool,
    pub(super) command_error: bool,
    pub(super) variable_errors: BTreeMap<String, String>,
    pub(super) backend_error: Option<String>,
    pub(super) saving: bool,
    pub(super) subscriptions: Vec<Subscription>,
}

impl EditorState {
    /// Opens the editor for `command`, or a new command for `None`.
    pub(super) fn new(
        command: Option<&SavedCommand>,
        mcp_enabled: bool,
        profile: Option<ActiveProfile>,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) -> Self {
        let source = match command {
            Some(command) => EditorSource::from_command(command, mcp_enabled),
            None => EditorSource::empty(profile.as_ref()),
        };
        Self::build(source, window, cx)
    }

    /// Opens the editor pre-filled with a draft the terminal created.
    pub(super) fn from_draft(
        draft: &CommandDraft,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) -> Self {
        Self::build(EditorSource::from_draft(draft), window, cx)
    }

    fn build(
        source: EditorSource,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) -> Self {
        let name = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(source.name.clone(), window, cx);
            state
        });
        let command = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(source.command_text.clone(), window, cx);
            state
        });
        let description = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(source.description.clone(), window, cx);
            state
        });
        let tag_input = cx.new(|cx| InputState::new(window, cx));
        let mut editor = Self {
            command_id: source.id,
            name,
            command,
            description,
            tag_input,
            tags: data::add_command_tags(&source.tags, ""),
            scope_type: source.scope_type,
            scope_id: source.scope_id,
            is_favorite: source.is_favorite,
            confirm_before_run: source.confirm_before_run,
            mcp_enabled: source.mcp_enabled,
            command_value: source.command_text,
            variables: Vec::new(),
            literal_names: Vec::new(),
            fields: BTreeMap::new(),
            name_error: false,
            command_error: false,
            variable_errors: BTreeMap::new(),
            backend_error: None,
            saving: false,
            subscriptions: Vec::new(),
        };
        let known: Vec<String> = source
            .variables
            .iter()
            .map(|variable| variable.name.clone())
            .collect();
        for variable in &source.variables {
            editor.variables.push(VariableSettings {
                name: variable.name.clone(),
                value_type: variable.value_type.clone(),
                is_required: variable.is_required,
            });
            let fields = editor.new_fields(
                variable.label.clone(),
                variable.default_value.clone(),
                variable.options_json.clone(),
                window,
                cx,
            );
            editor.fields.insert(variable.name.clone(), fields);
        }
        editor.literal_names = extract_placeholder_names(&editor.command_value)
            .into_iter()
            .filter(|name| !known.contains(name))
            .collect();
        editor.sync_placeholders(window, cx);
        editor.attach_subscriptions(window, cx);
        let focus = editor.name.clone();
        focus.update(cx, |state, cx| state.focus(window, cx));
        editor
    }

    /// The field entities of one variable, created with the values it had.
    fn new_fields(
        &self,
        label: String,
        default_value: Option<String>,
        options_json: Option<String>,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) -> VariableFields {
        let options_text = parse_choice_options(options_json.as_deref()).join("\n");
        let label = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(label, window, cx);
            state
        });
        let options = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_value(options_text, window, cx);
            state
        });
        let default = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(default_value.unwrap_or_default(), window, cx);
            state
        });
        VariableFields {
            label,
            options,
            default,
        }
    }

    /// Follows the command text: new placeholders get a definition, removed
    /// ones lose theirs, and the definitions keep the text's order.
    fn sync_placeholders(&mut self, window: &mut Window, cx: &mut Context<CommandLibraryView>) {
        let names = extract_placeholder_names(&self.command_value);
        let mut settings = Vec::with_capacity(names.len());
        for name in &names {
            match self
                .variables
                .iter()
                .find(|variable| &variable.name == name)
            {
                Some(existing) => settings.push(VariableSettings {
                    name: name.clone(),
                    value_type: existing.value_type.clone(),
                    is_required: existing.is_required,
                }),
                None => settings.push(VariableSettings {
                    name: name.clone(),
                    value_type: "text".to_owned(),
                    is_required: true,
                }),
            }
            if !self.fields.contains_key(name) {
                let fields = self.new_fields(String::new(), None, None, window, cx);
                self.fields.insert(name.clone(), fields);
            }
        }
        self.literal_names.retain(|name| names.contains(name));
        self.variable_errors.retain(|name, _| names.contains(name));
        self.fields.retain(|name, _| names.contains(name));
        self.variables = settings;
    }

    /// Mirrors the fields the editor reacts to.
    fn attach_subscriptions(&mut self, window: &mut Window, cx: &mut Context<CommandLibraryView>) {
        let command = self.command.clone();
        self.subscriptions.push(
            cx.subscribe_in(&command, window, |this, _, event, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(editor) = this.editor.as_mut() else {
                    return;
                };
                editor.command_value = editor.command.read(cx).value().to_string();
                editor.sync_placeholders(window, cx);
                cx.notify();
            }),
        );
        let name = self.name.clone();
        self.subscriptions
            .push(cx.subscribe_in(&name, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(editor) = this.editor.as_mut()
                {
                    editor.name_error = false;
                    cx.notify();
                }
            }));
        let tag_input = self.tag_input.clone();
        self.subscriptions
            .push(cx.subscribe_in(&tag_input, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
    }
}

/// Renders the open editor, if any.
pub(super) fn render(
    view: &mut CommandLibraryView,
    _window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) -> Option<AnyElement> {
    view.editor.as_ref()?;
    let theme = view.theme;
    let editing = view
        .editor
        .as_ref()
        .is_some_and(|editor| editor.command_id.is_some());
    let title = view.text(
        cx,
        if editing {
            keys::command_library::EDIT_TITLE
        } else {
            keys::command_library::NEW_TITLE
        },
    );
    let description = view.text(cx, keys::command_library::FORM_DESCRIPTION);
    let body = body(view, cx);
    let cancel = button(
        EDITOR_CANCEL_ID,
        view.text(cx, keys::COMMON_CANCEL),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| EDITOR_CANCEL_ID.to_string())
    .on_click(cx.listener(|this, _, window, cx| {
        this.editor = None;
        this.focus_search(window, cx);
        cx.notify();
    }));
    let saving = view.editor.as_ref().is_some_and(|editor| editor.saving);
    let save = button(
        EDITOR_SAVE_ID,
        view.text(cx, keys::COMMON_SAVE),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled: saving,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| EDITOR_SAVE_ID.to_string())
    .on_click(cx.listener(|this, _, window, cx| submit(this, window, cx)));
    let footer = div().flex().gap(px(8.0)).child(cancel).child(save);
    let mut parts = ModalParts::new(
        EDITOR_ID,
        EDITOR_TRAP_ID,
        title,
        body,
        footer,
        &view.dialog_focus,
    );
    parts.description = Some(description);
    parts.width = 600.0;
    parts.max_height = 680.0;
    Some(modal(
        theme,
        parts,
        cx,
        |this: &mut CommandLibraryView, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                this.editor = None;
                this.focus_search(window, cx);
                cx.notify();
            }
        },
    ))
}

/// The editor's fields, in the WebView's order.
fn body(view: &mut CommandLibraryView, cx: &mut Context<CommandLibraryView>) -> AnyElement {
    let theme = view.theme;
    let Some(editor) = view.editor.as_ref() else {
        return div().into_any_element();
    };
    let name = editor.name.clone();
    let command = editor.command.clone();
    let description = editor.description.clone();
    let name_error = editor.name_error;
    let command_error = editor.command_error;
    let name_label = view.text(cx, keys::command_library::FORM_NAME);
    let command_label = view.text(cx, keys::command_library::FORM_COMMAND);
    let command_hint = view.text(cx, keys::command_library::FORM_COMMAND_HINT);
    let description_label = view.text(cx, keys::command_library::FORM_DESCRIPTION_LABEL);
    let name_required = view.text(cx, keys::command_library::FORM_NAME_REQUIRED);
    let command_required = view.text(cx, keys::command_library::FORM_COMMAND_REQUIRED);
    let mut form = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, name_label))
                .child(
                    div()
                        .id(EDITOR_NAME_ID)
                        .debug_selector(|| EDITOR_NAME_ID.to_string())
                        .child(text_field(&name, theme, 32.0)),
                )
                .children(name_error.then(|| field_error(theme, name_required))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, command_label))
                .child(
                    div()
                        .id(EDITOR_COMMAND_ID)
                        .debug_selector(|| EDITOR_COMMAND_ID.to_string())
                        .child(textarea_field(&command, theme, 96.0)),
                )
                .child(if command_error {
                    field_error(theme, command_required)
                } else {
                    hint(theme, command_hint)
                }),
        )
        .child(variables_section(view, cx))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(caption(theme, description_label))
                .child(
                    div()
                        .id(EDITOR_DESCRIPTION_ID)
                        .debug_selector(|| EDITOR_DESCRIPTION_ID.to_string())
                        .child(textarea_field(&description, theme, 60.0)),
                ),
        )
        .child(tags_section(view, cx))
        .child(scope_section(view, cx))
        .child(switches_section(view, cx));
    if let Some(error) = backend_error(view, cx) {
        form = form.child(error);
    }
    form.into_any_element()
}

/// The backend's save failure, shown above the footer.
fn backend_error(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
) -> Option<Div> {
    let theme = view.theme;
    let error = view.editor.as_ref()?.backend_error.clone()?;
    let save_failed = view.text(cx, keys::command_library::MESSAGE_SAVE_FAILED);
    Some(
        div().child(
            div()
                .id(EDITOR_ERROR_ID)
                .debug_selector(|| EDITOR_ERROR_ID.to_string())
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(field_error(theme, save_failed))
                .child(hint(theme, error)),
        ),
    )
}
