//! Rendering for the inline custom-agent editor card.
//!
//! The card follows the local-shells editor: an explicit Save and Cancel,
//! an inline error banner on failure, and the draft kept while a save is in
//! flight. Every input entity belongs to the editor state, so switching the
//! integration mode never discards what the user typed.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, FontWeight, Role, Stateful, div, px};
use tterm_core::agents::custom::{HookTransport, JsonHookSchema};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::color_swatches::TAB_ICON_COLORS;
use tterm_ui::components::icons::{BAN, TRIANGLE_ALERT, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, parse_hex_color, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::NotificationSetting;
use super::custom_agent_editor::{
    CUSTOM_AGENT_CANCEL_ID, CUSTOM_AGENT_COLOR_PREFIX, CUSTOM_AGENT_DIR_INPUT_ID,
    CUSTOM_AGENT_EDITOR_ID, CUSTOM_AGENT_ENV_INPUT_ID, CUSTOM_AGENT_ERROR_ID,
    CUSTOM_AGENT_EVENTS_INPUT_ID, CUSTOM_AGENT_EXECUTABLES_INPUT_ID, CUSTOM_AGENT_FILE_INPUT_ID,
    CUSTOM_AGENT_ICON_PREFIX, CUSTOM_AGENT_ICONS, CUSTOM_AGENT_ID_BADGE_ID,
    CUSTOM_AGENT_ID_INPUT_ID, CUSTOM_AGENT_NAME_INPUT_ID, CUSTOM_AGENT_PLUGIN_CONTENT_INPUT_ID,
    CUSTOM_AGENT_PLUGIN_PATH_INPUT_ID, CUSTOM_AGENT_REPORTS_STOPS_ID, CUSTOM_AGENT_RESUME_INPUT_ID,
    CUSTOM_AGENT_SAVE_ID, CustomAgentEditorState, CustomAgentMode, custom_agent_color_id,
    custom_agent_icon_id, custom_agent_mode_id, custom_agent_schema_id, custom_agent_transport_id,
};
use super::layout::choice_button;

/// The editor's values and inputs cloned out of the borrowed state, so the
/// render helpers never hold a borrow of the page while they build listeners.
struct EditorDraft {
    editing_key: Option<String>,
    mode: CustomAgentMode,
    icon: String,
    color: String,
    reports_stops: bool,
    schema: JsonHookSchema,
    transport: HookTransport,
    error: Option<String>,
    id_input: Entity<InputState>,
    name_input: Entity<InputState>,
    executables_input: Entity<InputState>,
    resume_input: Entity<InputState>,
    env_input: Entity<InputState>,
    dir_input: Entity<InputState>,
    file_input: Entity<InputState>,
    events_input: Entity<InputState>,
    plugin_path_input: Entity<InputState>,
    plugin_content_input: Entity<TextareaState>,
}

impl EditorDraft {
    fn from_state(state: &CustomAgentEditorState) -> Self {
        Self {
            editing_key: state.editing_key.clone(),
            mode: state.mode,
            icon: state.icon.clone(),
            color: state.color.clone(),
            reports_stops: state.reports_stops,
            schema: state.schema.clone(),
            transport: state.transport.clone(),
            error: state.error.clone(),
            id_input: state.id_input.clone(),
            name_input: state.name_input.clone(),
            executables_input: state.executables_input.clone(),
            resume_input: state.resume_input.clone(),
            env_input: state.env_input.clone(),
            dir_input: state.dir_input.clone(),
            file_input: state.file_input.clone(),
            events_input: state.events_input.clone(),
            plugin_path_input: state.plugin_path_input.clone(),
            plugin_content_input: state.plugin_content_input.clone(),
        }
    }
}

impl NotificationSetting {
    /// Renders the inline editor when one is open.
    pub(super) fn custom_agent_editor_panel(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let draft = EditorDraft::from_state(self.custom_agent_editor.as_ref()?);
        let theme = self.theme;
        let title_key = if draft.editing_key.is_some() {
            keys::notifications::AGENTS_CUSTOM_EDITOR_EDIT_TITLE
        } else {
            keys::notifications::AGENTS_CUSTOM_EDITOR_ADD_TITLE
        };
        let title = self.text(cx, title_key);
        let mut panel = div()
            .id(CUSTOM_AGENT_EDITOR_ID)
            .debug_selector(|| CUSTOM_AGENT_EDITOR_ID.to_string())
            .mt(px(8.0))
            .p(px(12.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 1.0))
            .bg(hsla(theme.colors.muted, 0.4))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(theme.colors.foreground, 1.0))
                    .child(title),
            )
            .child(self.editor_identity_fields(&draft, cx))
            .child(self.editor_appearance_fields(&draft, cx))
            .child(self.editor_behavior_fields(&draft, cx))
            .child(self.editor_mode_selector(&draft, cx));
        panel = match draft.mode {
            CustomAgentMode::Manual => panel,
            CustomAgentMode::JsonHooks => panel.child(self.editor_json_hooks_fields(&draft, cx)),
            CustomAgentMode::PluginFile => panel.child(self.editor_plugin_fields(&draft, cx)),
        };
        if let Some(error) = draft.error.clone() {
            panel = panel.child(editor_error_banner(theme, &error));
        }
        Some(panel.child(self.editor_buttons(cx)))
    }

    fn editor_identity_fields(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let id_label = self.text(cx, keys::notifications::AGENTS_CUSTOM_ID_LABEL);
        let id_hint = self.text(cx, keys::notifications::AGENTS_CUSTOM_ID_HINT);
        let name_label = self.text(cx, keys::notifications::AGENTS_CUSTOM_NAME_LABEL);
        let id_part = match &draft.editing_key {
            Some(key) => div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(editor_label(theme, id_label))
                .child(
                    div()
                        .id(CUSTOM_AGENT_ID_BADGE_ID)
                        .debug_selector(|| CUSTOM_AGENT_ID_BADGE_ID.to_string())
                        .h(px(36.0))
                        .flex()
                        .items_center()
                        .px(px(12.0))
                        .rounded(px(6.0))
                        .border(px(1.0))
                        .border_color(hsla(theme.colors.border, 1.0))
                        .text_size(px(13.0))
                        .text_color(hsla(theme.colors.muted_foreground, 1.0))
                        .child(key.clone())
                        .test_support(),
                ),
            None => editor_field(
                theme,
                id_label,
                Some(id_hint),
                CUSTOM_AGENT_ID_INPUT_ID,
                &draft.id_input,
                self.saving,
            ),
        };
        div()
            .flex()
            .gap(px(12.0))
            .items_start()
            .child(div().flex_1().min_w_0().child(id_part))
            .child(div().flex_1().min_w_0().child(editor_field(
                theme,
                name_label,
                None,
                CUSTOM_AGENT_NAME_INPUT_ID,
                &draft.name_input,
                self.saving,
            )))
    }

    fn editor_appearance_fields(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::notifications::AGENTS_CUSTOM_ICON_LABEL);
        let fallback = hsla(theme.colors.foreground, 1.0);
        let mut icons = div().flex().flex_wrap().items_center().gap(px(6.0));
        for option in CUSTOM_AGENT_ICONS {
            let selector = custom_agent_icon_id(option);
            let checked = draft.icon == option;
            let glyph = tab_icon_glyph(TabIconGlyphProps {
                icon: option,
                color: &draft.color,
                fallback_color: fallback,
                size: 16.0,
                local_badge: false,
                badge_fg: fallback,
                badge_bg: fallback,
            });
            let picked = option.to_string();
            let click_id = selector.clone();
            icons = icons.child(
                div()
                    .id(selector)
                    .debug_selector(move || click_id.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(if checked {
                        hsla(theme.colors.primary, 1.0)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .when(checked, |this| this.bg(hsla(theme.colors.muted, 1.0)))
                    .cursor_pointer()
                    .role(Role::RadioButton)
                    .aria_selected(checked)
                    .aria_label(format!("{CUSTOM_AGENT_ICON_PREFIX}{option}"))
                    .hover(|style| style.bg(hsla(theme.colors.muted, 1.0)))
                    .child(glyph)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = this.custom_agent_editor.as_mut() {
                            editor.icon = picked.clone();
                        }
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        let mut colors = div().flex().flex_wrap().items_center().gap(px(6.0));
        let choices = std::iter::once("").chain(TAB_ICON_COLORS.iter().copied());
        for choice in choices {
            let selector = custom_agent_color_id(choice);
            let checked = draft.color.eq_ignore_ascii_case(choice);
            let fill = parse_hex_color(choice).unwrap_or_else(gpui_kit::transparent_black);
            let swatch = if choice.is_empty() {
                icon(BAN, hsla(theme.colors.muted_foreground, 1.0), 12.0).into_any_element()
            } else {
                div()
                    .size(px(14.0))
                    .rounded(px(7.0))
                    .bg(fill)
                    .into_any_element()
            };
            let picked = choice.to_string();
            let click_id = selector.clone();
            let aria = if choice.is_empty() {
                format!("{CUSTOM_AGENT_COLOR_PREFIX}none")
            } else {
                format!(
                    "{CUSTOM_AGENT_COLOR_PREFIX}{}",
                    choice.trim_start_matches('#')
                )
            };
            colors = colors.child(
                div()
                    .id(selector)
                    .debug_selector(move || click_id.clone())
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(12.0))
                    .border(px(2.0))
                    .border_color(if checked {
                        hsla(theme.colors.primary, 1.0)
                    } else {
                        hsla(theme.colors.border, 1.0)
                    })
                    .cursor_pointer()
                    .role(Role::RadioButton)
                    .aria_selected(checked)
                    .aria_label(aria)
                    .child(swatch)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = this.custom_agent_editor.as_mut() {
                            editor.color = picked.clone();
                        }
                        cx.notify();
                    }))
                    .test_support(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(editor_label(theme, label))
            .child(icons)
            .child(colors)
    }

    fn editor_behavior_fields(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let executables_label = self.text(cx, keys::notifications::AGENTS_CUSTOM_EXECUTABLES_LABEL);
        let executables_hint = self.text(cx, keys::notifications::AGENTS_CUSTOM_EXECUTABLES_HINT);
        let resume_label = self.text(cx, keys::notifications::AGENTS_CUSTOM_RESUME_LABEL);
        let resume_hint = self.text(cx, keys::notifications::AGENTS_CUSTOM_RESUME_HINT);
        let stops_label = self.text(cx, keys::notifications::AGENTS_CUSTOM_REPORTS_STOPS);
        let entity = cx.entity().downgrade();
        let control = switch(
            CUSTOM_AGENT_REPORTS_STOPS_ID,
            SwitchState {
                checked: draft.reports_stops,
                disabled: self.saving,
                ..SwitchState::default()
            },
            theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| {
                    if let Some(editor) = this.custom_agent_editor.as_mut() {
                        editor.reports_stops = next;
                    }
                    cx.notify();
                });
            },
        )
        .flex_shrink_0()
        .debug_selector(|| CUSTOM_AGENT_REPORTS_STOPS_ID.to_string())
        .accessibility_label(stops_label.clone());
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(editor_field(
                theme,
                executables_label,
                Some(executables_hint),
                CUSTOM_AGENT_EXECUTABLES_INPUT_ID,
                &draft.executables_input,
                self.saving,
            ))
            .child(editor_field(
                theme,
                resume_label,
                Some(resume_hint),
                CUSTOM_AGENT_RESUME_INPUT_ID,
                &draft.resume_input,
                self.saving,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(editor_label(theme, stops_label))
                    .child(control),
            )
    }

    fn editor_mode_selector(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::notifications::AGENTS_CUSTOM_MODE_LABEL);
        let choices = [
            (
                CustomAgentMode::Manual,
                keys::notifications::AGENTS_CUSTOM_MODE_MANUAL,
            ),
            (
                CustomAgentMode::JsonHooks,
                keys::notifications::AGENTS_CUSTOM_MODE_HOOKS,
            ),
            (
                CustomAgentMode::PluginFile,
                keys::notifications::AGENTS_CUSTOM_MODE_PLUGIN,
            ),
        ];
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (choice, key) in choices {
            let id = custom_agent_mode_id(choice).to_string();
            let text = self.text(cx, key);
            let entity = cx.entity().downgrade();
            row = row.child(choice_button(
                id,
                text,
                draft.mode == choice,
                self.saving,
                theme,
                move |_, _, app| {
                    let _ = entity.update(app, |this, cx| {
                        if let Some(editor) = this.custom_agent_editor.as_mut() {
                            editor.mode = choice;
                        }
                        cx.notify();
                    });
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(editor_label(theme, label))
            .child(row)
    }

    fn editor_json_hooks_fields(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_ENV_LABEL),
                None,
                CUSTOM_AGENT_ENV_INPUT_ID,
                &draft.env_input,
                self.saving,
            ))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_DIR_LABEL),
                None,
                CUSTOM_AGENT_DIR_INPUT_ID,
                &draft.dir_input,
                self.saving,
            ))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_FILE_LABEL),
                None,
                CUSTOM_AGENT_FILE_INPUT_ID,
                &draft.file_input,
                self.saving,
            ))
            .child(self.editor_schema_selector(draft, cx))
            .child(self.editor_transport_selector(draft, cx))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_EVENTS_LABEL),
                None,
                CUSTOM_AGENT_EVENTS_INPUT_ID,
                &draft.events_input,
                self.saving,
            ))
    }

    fn editor_schema_selector(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::notifications::AGENTS_CUSTOM_SCHEMA_LABEL);
        let choices = [
            (
                JsonHookSchema::NestedGroups,
                keys::notifications::AGENTS_CUSTOM_SCHEMA_NESTED,
            ),
            (
                JsonHookSchema::FlatCommands,
                keys::notifications::AGENTS_CUSTOM_SCHEMA_FLAT,
            ),
        ];
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (schema, key) in choices {
            let id = custom_agent_schema_id(&schema).to_string();
            let text = self.text(cx, key);
            let entity = cx.entity().downgrade();
            let picked = schema.clone();
            row = row.child(choice_button(
                id,
                text,
                draft.schema == schema,
                self.saving,
                theme,
                move |_, _, app| {
                    let _ = entity.update(app, |this, cx| {
                        if let Some(editor) = this.custom_agent_editor.as_mut() {
                            editor.schema = picked.clone();
                        }
                        cx.notify();
                    });
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(editor_label(theme, label))
            .child(row)
    }

    fn editor_transport_selector(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::notifications::AGENTS_CUSTOM_TRANSPORT_LABEL);
        let choices = [
            (
                HookTransport::PosixTtyWalk,
                keys::notifications::AGENTS_CUSTOM_TRANSPORT_TTY,
            ),
            (
                HookTransport::PosixTtyWalkJsonStdout,
                keys::notifications::AGENTS_CUSTOM_TRANSPORT_TTY_JSON,
            ),
            (
                HookTransport::ClaudeTerminalSequence,
                keys::notifications::AGENTS_CUSTOM_TRANSPORT_CLAUDE,
            ),
            (
                HookTransport::DirectTty,
                keys::notifications::AGENTS_CUSTOM_TRANSPORT_DIRECT,
            ),
        ];
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (transport, key) in choices {
            let id = custom_agent_transport_id(&transport).to_string();
            let text = self.text(cx, key);
            let entity = cx.entity().downgrade();
            let picked = transport.clone();
            row = row.child(choice_button(
                id,
                text,
                draft.transport == transport,
                self.saving,
                theme,
                move |_, _, app| {
                    let _ = entity.update(app, |this, cx| {
                        if let Some(editor) = this.custom_agent_editor.as_mut() {
                            editor.transport = picked.clone();
                        }
                        cx.notify();
                    });
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(editor_label(theme, label))
            .child(row)
    }

    fn editor_plugin_fields(&self, draft: &EditorDraft, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_ENV_LABEL),
                None,
                CUSTOM_AGENT_ENV_INPUT_ID,
                &draft.env_input,
                self.saving,
            ))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_DIR_LABEL),
                None,
                CUSTOM_AGENT_DIR_INPUT_ID,
                &draft.dir_input,
                self.saving,
            ))
            .child(editor_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_PLUGIN_PATH_LABEL),
                None,
                CUSTOM_AGENT_PLUGIN_PATH_INPUT_ID,
                &draft.plugin_path_input,
                self.saving,
            ))
            .child(editor_textarea_field(
                theme,
                self.text(cx, keys::notifications::AGENTS_CUSTOM_PLUGIN_CONTENT_LABEL),
                CUSTOM_AGENT_PLUGIN_CONTENT_INPUT_ID,
                &draft.plugin_content_input,
                self.saving,
            ))
    }

    fn editor_buttons(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let cancel = self.text(cx, keys::notifications::AGENTS_CUSTOM_CANCEL);
        let save = self.text(cx, keys::notifications::AGENTS_CUSTOM_SAVE);
        let state = ButtonState {
            disabled: self.saving,
            ..ButtonState::default()
        };
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(
                button(
                    CUSTOM_AGENT_CANCEL_ID,
                    cancel.clone(),
                    Variant::Ghost,
                    ButtonSize::Sm,
                    state,
                    theme,
                )
                .debug_selector(|| CUSTOM_AGENT_CANCEL_ID.to_string())
                .role(Role::Button)
                .aria_label(cancel)
                .on_click(cx.listener(|this, _, _, cx| this.close_custom_agent_editor(cx)))
                .test_support(),
            )
            .child(
                button(
                    CUSTOM_AGENT_SAVE_ID,
                    save.clone(),
                    Variant::Default,
                    ButtonSize::Sm,
                    state,
                    theme,
                )
                .debug_selector(|| CUSTOM_AGENT_SAVE_ID.to_string())
                .role(Role::Button)
                .aria_label(save)
                .on_click(cx.listener(|this, _, _, cx| this.save_custom_agent_editor(cx)))
                .test_support(),
            )
    }
}

fn editor_label(theme: Theme, label: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(label)
}

fn editor_field(
    theme: Theme,
    label: String,
    hint: Option<String>,
    id: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
) -> Div {
    let mut field = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(editor_label(theme, label))
        .child(
            input(
                state,
                InputOptions {
                    disabled,
                    theme: Some(theme),
                    ..InputOptions::default()
                },
            )
            .id(id)
            .debug_selector(move || id.to_string())
            .test_support(),
        );
    if let Some(hint) = hint {
        field = field.child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .whitespace_normal()
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(hint),
        );
    }
    field
}

fn editor_textarea_field(
    theme: Theme,
    label: String,
    id: &'static str,
    state: &Entity<TextareaState>,
    disabled: bool,
) -> Div {
    let colors = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(editor_label(theme, label))
        .child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .h(px(180.0))
                .w_full()
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(colors.input, 1.0))
                .bg(hsla(
                    colors.input,
                    if theme.uses_dark_variant() { 0.3 } else { 0.0 },
                ))
                .opacity(if disabled { 0.5 } else { 1.0 })
                .child(
                    Textarea::new(state)
                        .appearance(false)
                        .bordered(false)
                        .disabled(disabled)
                        .size_full()
                        .p(px(8.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.foreground, 1.0)),
                )
                .test_support(),
        )
}

fn editor_error_banner(theme: Theme, message: &str) -> impl IntoElement {
    let colors = theme.colors;
    div()
        .id(CUSTOM_AGENT_ERROR_ID)
        .debug_selector(|| CUSTOM_AGENT_ERROR_ID.to_string())
        .flex()
        .items_start()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .px(px(12.0))
        .py(px(8.0))
        .child(div().flex_shrink_0().child(icon(
            TRIANGLE_ALERT,
            hsla(colors.destructive, 1.0),
            14.0,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
}
