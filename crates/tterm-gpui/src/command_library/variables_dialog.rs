//! The variables dialog: one field per placeholder the command asks for,
//! a masked preview of the command, and the exact substituted text on submit.
//!
//! Secrets never start pre-filled and are masked in the preview; the text the
//! dialog submits is the unmasked substitution, and placeholders the command
//! does not define stay literal. The values are kept as an ordered list and
//! collected into the map the core's helpers take at the call site, because
//! this crate does not depend on the map type itself.

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Entity, KeyDownEvent, SharedString, Subscription, Window, div, px,
};
use tterm_core::command_library::models::{CommandVariable, SavedCommand};
use tterm_core::command_library::variables::{
    VariableValueError, initial_variable_values, parse_choice_options, render_command_text,
    validate_variable_values,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::command_library::variable_value_error_key;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{BRACES, icon};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::components::select::{Select, SelectChanged};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::CommandLibraryView;
use super::dialog::{ModalParts, caption, field_error, hint, modal, text_field};

pub(super) const VARIABLES_ID: &str = "command-library-variables";
const VARIABLES_TRAP_ID: &str = "command-library-variables-trap";
pub(crate) const VARIABLES_SUBMIT_ID: &str = "command-library-variables-submit";
pub(super) const VARIABLES_CANCEL_ID: &str = "command-library-variables-cancel";
pub(super) const VARIABLES_PREVIEW_ID: &str = "command-library-variables-preview";

/// The selector of one variable's field.
pub(crate) fn variable_input_id(name: &str) -> String {
    format!("command-library-variable-{name}")
}

/// The selector of one variable's validation message.
pub(super) fn variable_error_id(name: &str) -> String {
    format!("command-library-variable-{name}-error")
}

/// Where a filled-in command goes once the variables dialog is submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InsertDestination {
    /// Typed into the focused terminal.
    Terminal,
    /// Handed to the compose bar, to be sent from there.
    Composer,
}

/// How the dialog is opened: its destination and the label its optional
/// choice fields show.
pub(super) struct VariablesOptions<'a> {
    pub(super) destination: InsertDestination,
    /// The localized text an optional choice shows for "no value".
    pub(super) no_value: &'a str,
}

/// One choice variable's control: the select over its options plus the
/// placeholder entry an optional variable offers.
#[derive(Clone)]
struct ChoiceControl {
    select: Entity<Select>,
    options: Vec<String>,
    /// One when the "no value" entry comes first.
    offset: usize,
}

/// The open variables dialog.
pub(super) struct VariablesState {
    command: SavedCommand,
    variables: Vec<CommandVariable>,
    values: Vec<(String, String)>,
    destination: InsertDestination,
    errors: BTreeMap<String, String>,
    inputs: BTreeMap<String, Entity<InputState>>,
    choices: BTreeMap<String, ChoiceControl>,
    submissions: Vec<Subscription>,
}

impl VariablesState {
    /// Opens the dialog over `command` with the first value of each variable.
    pub(super) fn new(
        command: &SavedCommand,
        variables: Vec<CommandVariable>,
        options: VariablesOptions<'_>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) -> Self {
        let initial = initial_variable_values(&variables);
        let mut state = Self {
            command: command.clone(),
            destination: options.destination,
            values: variables
                .iter()
                .map(|variable| {
                    (
                        variable.name.clone(),
                        initial.get(&variable.name).cloned().unwrap_or_default(),
                    )
                })
                .collect(),
            variables,
            errors: BTreeMap::new(),
            inputs: BTreeMap::new(),
            choices: BTreeMap::new(),
            submissions: Vec::new(),
        };
        state.build_controls(options.no_value, theme, window, cx);
        state.focus_first(window, cx);
        state
    }

    /// Replaces the palette on every mounted choice select control.
    pub(super) fn set_theme(&self, theme: Theme, cx: &mut Context<CommandLibraryView>) {
        for choice in self.choices.values() {
            choice
                .select
                .update(cx, |select, cx| select.set_theme(theme, cx));
        }
    }

    /// Creates the field entities each variable renders with.
    fn build_controls(
        &mut self,
        no_value: &str,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) {
        for variable in self.variables.clone() {
            let value = self.value(&variable.name).to_owned();
            if variable.value_type == "choice" {
                self.build_choice(&variable, value, no_value, theme, window, cx);
            } else {
                let masked = variable.value_type == "secret";
                let input = cx.new(|cx| InputState::new(window, cx).masked(masked));
                input.update(cx, |field, cx| field.set_value(value, window, cx));
                self.submissions
                    .push(cx.subscribe_in(&input, window, |this, _, event, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            if let Some(state) = this.variables.as_mut() {
                                state.sync_values(cx);
                            }
                            cx.notify();
                        }
                    }));
                self.inputs.insert(variable.name.clone(), input);
            }
        }
    }

    /// Creates one choice variable's select.
    fn build_choice(
        &mut self,
        variable: &CommandVariable,
        value: String,
        no_value: &str,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<CommandLibraryView>,
    ) {
        let options = parse_choice_options(variable.options_json.as_deref());
        let offset = usize::from(!variable.is_required);
        let selected = options
            .iter()
            .position(|option| option == &value)
            .map_or(0, |index| index + offset);
        let mut labels: Vec<SharedString> = options.iter().cloned().map(Into::into).collect();
        if offset == 1 {
            labels.insert(0, SharedString::from(no_value.to_owned()));
        }
        let id = format!("{}-select", variable_input_id(&variable.name));
        let select = cx.new(|select_cx| Select::new(id, labels, selected, theme, select_cx));
        let name = variable.name.clone();
        self.submissions.push(cx.subscribe_in(
            &select,
            window,
            move |this, _, event: &SelectChanged, _, cx| {
                if let Some(state) = this.variables.as_mut() {
                    state.choose(&name, event.0);
                }
                cx.notify();
            },
        ));
        self.choices.insert(
            variable.name.clone(),
            ChoiceControl {
                select,
                options,
                offset,
            },
        );
    }

    /// The current value of one variable.
    pub(super) fn value(&self, name: &str) -> &str {
        self.values
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map_or("", |(_, value)| value.as_str())
    }

    /// Copies every field's text back into the value list.
    fn sync_values(&mut self, cx: &mut Context<CommandLibraryView>) {
        let names: Vec<String> = self.inputs.keys().cloned().collect();
        for name in names {
            if let Some(input) = self.inputs.get(&name) {
                let value = input.read(cx).value().to_string();
                self.set(&name, value);
            }
        }
    }

    /// Stores one variable's value.
    fn set(&mut self, name: &str, value: String) {
        if let Some(entry) = self
            .values
            .iter_mut()
            .find(|(candidate, _)| candidate == name)
        {
            entry.1 = value;
        }
        self.errors.remove(name);
    }

    /// Applies a choice select's new index.
    fn choose(&mut self, name: &str, index: usize) {
        let Some(control) = self.choices.get(name) else {
            return;
        };
        let options = control.options.clone();
        let offset = control.offset;
        let value = if offset == 1 && index == 0 {
            String::new()
        } else {
            options
                .get(index.saturating_sub(offset))
                .cloned()
                .unwrap_or_default()
        };
        self.set(name, value);
    }

    /// Focuses the first field so typing starts in the dialog.
    fn focus_first(&self, window: &mut Window, cx: &mut Context<CommandLibraryView>) {
        let first = self
            .variables
            .first()
            .and_then(|variable| self.inputs.get(&variable.name).cloned());
        if let Some(input) = first {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
    }

    /// The problems with the values entered so far.
    fn value_errors(&self) -> BTreeMap<String, VariableValueError> {
        let values = self.values.iter().cloned().collect();
        validate_variable_values(&self.variables, &values)
            .into_iter()
            .collect()
    }

    /// The substituted command, with secrets masked for the preview.
    pub(super) fn rendered(&self, mask: bool) -> String {
        let values = self.values.iter().cloned().collect();
        render_command_text(&self.command.command_text, &self.variables, &values, mask)
    }
}

/// Renders the open variables dialog, if any.
pub(super) fn render(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) -> Option<AnyElement> {
    view.variables.as_ref()?;
    let theme = view.theme;
    let title = view
        .variables
        .as_ref()
        .map(|state| state.command.name.clone())
        .unwrap_or_default();
    let description = view.text(cx, keys::command_library::VARIABLES_FILL_DESCRIPTION);
    let body = body(view, window, cx);
    let cancel = button(
        VARIABLES_CANCEL_ID,
        view.text(cx, keys::COMMON_CANCEL),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| VARIABLES_CANCEL_ID.to_string())
    .on_click(cx.listener(|this, _, window, cx| {
        this.variables = None;
        this.focus_search(window, cx);
        cx.notify();
    }));
    let submit = button(
        VARIABLES_SUBMIT_ID,
        view.text(cx, keys::command_library::INSERT),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| VARIABLES_SUBMIT_ID.to_string())
    .on_click(cx.listener(|this, _, window, cx| submit(this, window, cx)));
    let footer = div().flex().gap(px(8.0)).child(cancel).child(submit);
    let mut parts = ModalParts::new(
        VARIABLES_ID,
        VARIABLES_TRAP_ID,
        title,
        body,
        footer,
        &view.dialog_focus,
    );
    parts.description = Some(description);
    parts.width = 540.0;
    parts.max_height = 620.0;
    Some(modal(
        theme,
        parts,
        cx,
        |this: &mut CommandLibraryView, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                this.variables = None;
                this.focus_search(window, cx);
                cx.notify();
            }
        },
    ))
}

/// The variable fields and the masked preview.
fn body(
    view: &mut CommandLibraryView,
    window: &Window,
    cx: &mut Context<CommandLibraryView>,
) -> AnyElement {
    let theme = view.theme;
    let colors = theme.colors;
    let Some(state) = view.variables.as_ref() else {
        return div().into_any_element();
    };
    let variables = state.variables.clone();
    let inputs = state.inputs.clone();
    let choices = state.choices.clone();
    let stored_errors = state.errors.clone();
    let preview = state.rendered(true);
    let mut form = div().flex().flex_col().gap(px(12.0));
    for variable in &variables {
        let name = variable.name.clone();
        let value_type = variable.value_type.clone();
        let label = variable.label.clone();
        let required = variable.is_required;
        let error = stored_errors.get(&name).cloned();
        let optional = view.text(cx, keys::command_library::VARIABLES_OPTIONAL);
        let field = variable_field(view, cx, window, &name, &value_type, &inputs, &choices);
        let mut row = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(caption(theme, label))
                    .children((!required).then(|| {
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(optional.clone())
                    })),
            )
            .child(field);
        if let Some(error) = error {
            let id = variable_error_id(&name);
            row = row.child(
                div()
                    .id(id.clone())
                    .debug_selector(move || id.clone())
                    .child(field_error(theme, error)),
            );
        }
        form = form.child(row);
    }
    let preview_caption = view.text(cx, keys::command_library::COMMAND_PREVIEW);
    form.child(
        div()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .bg(hsla(colors.muted, 0.3))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(icon(BRACES, hsla(colors.muted_foreground, 1.0), 12.0))
                    .child(hint(theme, preview_caption)),
            )
            .child(
                div()
                    .id(VARIABLES_PREVIEW_ID)
                    .debug_selector(|| VARIABLES_PREVIEW_ID.to_string())
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .flex()
                    .flex_wrap()
                    .child(preview),
            ),
    )
    .into_any_element()
}

/// One variable's control.
fn variable_field(
    view: &mut CommandLibraryView,
    cx: &mut Context<CommandLibraryView>,
    window: &Window,
    name: &str,
    value_type: &str,
    inputs: &BTreeMap<String, Entity<InputState>>,
    choices: &BTreeMap<String, ChoiceControl>,
) -> AnyElement {
    let theme = view.theme;
    let id = variable_input_id(name);
    if value_type == "choice" {
        return match choices.get(name) {
            Some(control) => div()
                .id(id.clone())
                .debug_selector(move || id.clone())
                .child(control.select.clone())
                .into_any_element(),
            None => div().into_any_element(),
        };
    }
    let control = inputs.get(name).cloned();
    let Some(input) = control else {
        return div().into_any_element();
    };
    if value_type == "secret" {
        let reveal_id = format!("{id}-reveal");
        return div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .w_full()
            .child(password_input(
                reveal_id,
                &input,
                PasswordOptions {
                    theme: Some(theme),
                    ..PasswordOptions::default()
                },
                window,
                cx,
            ))
            .into_any_element();
    }
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .child(text_field(&input, theme, 32.0))
        .into_any_element()
}

/// Validates the values, then inserts the substituted command.
fn submit(
    view: &mut CommandLibraryView,
    window: &mut Window,
    cx: &mut Context<CommandLibraryView>,
) {
    let errors = {
        let Some(state) = view.variables.as_mut() else {
            return;
        };
        state.sync_values(cx);
        state.value_errors()
    };
    if !errors.is_empty() {
        let mut messages = BTreeMap::new();
        for (name, error) in errors {
            let key = variable_value_error_key(error);
            messages.insert(name, view.text(cx, key));
        }
        if let Some(state) = view.variables.as_mut() {
            state.errors = messages;
        }
        cx.notify();
        return;
    }
    let (command, text, destination) = {
        let Some(state) = view.variables.as_ref() else {
            return;
        };
        (
            state.command.clone(),
            state.rendered(false),
            state.destination,
        )
    };
    match destination {
        InsertDestination::Terminal => {
            if !view.insert_now(Some(command.id.clone()), text, window, cx) {
                return;
            }
            view.variables = None;
            view.close(window, cx);
        }
        InsertDestination::Composer => {
            view.variables = None;
            view.hand_to_composer(&command, text, window, cx);
        }
    }
}
