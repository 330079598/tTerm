//! Rendering for the language cards, the SFTP defaults, the startup restore
//! switches and the close behavior.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{Div, FontWeight, Role, Stateful, div, px};
use tterm_ui::components::icons::{
    APP_WINDOW, CHECK, FOLDER, LANGUAGES, SETTINGS, TRIANGLE_ALERT, icon,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::*;

/// The SFTP start directory choices in the order the reference page shows them.
const SFTP_START_CHOICES: [(SftpStartDirectory, &str, TranslationKey); 3] = [
    (
        SftpStartDirectory::Home,
        SFTP_START_HOME_ID,
        keys::general::SFTP_START_HOME,
    ),
    (
        SftpStartDirectory::Last,
        SFTP_START_LAST_ID,
        keys::general::SFTP_START_LAST,
    ),
    (
        SftpStartDirectory::Terminal,
        SFTP_START_TERMINAL_ID,
        keys::general::SFTP_START_TERMINAL,
    ),
];

/// The external upload choices, from the value the edit stores to its label.
const EXTERNAL_UPLOAD_CHOICES: [(&str, &str, TranslationKey); 2] = [
    (
        "ask",
        SFTP_EXTERNAL_ASK_ID,
        keys::general::SFTP_EXTERNAL_UPLOAD_ASK,
    ),
    (
        "auto",
        SFTP_EXTERNAL_AUTO_ID,
        keys::general::SFTP_EXTERNAL_UPLOAD_AUTO,
    ),
];

/// The close behavior choices in the order the reference select shows them.
const CLOSE_BEHAVIOR_CHOICES: [(CloseBehavior, &str, TranslationKey); 3] = [
    (
        CloseBehavior::Ask,
        CLOSE_ASK_ID,
        keys::general::CLOSE_BEHAVIOR_ASK,
    ),
    (
        CloseBehavior::Tray,
        CLOSE_TRAY_ID,
        keys::general::CLOSE_BEHAVIOR_TRAY,
    ),
    (
        CloseBehavior::Quit,
        CLOSE_QUIT_ID,
        keys::general::CLOSE_BEHAVIOR_QUIT,
    ),
];

/// One button of a segmented choice row.
struct ChoiceOption {
    id: &'static str,
    label: String,
    active: bool,
    choice: Choice,
}

/// The save a choice button performs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Language(Language),
    SftpStartDirectory(SftpStartDirectory),
    ExternalUpload(&'static str),
    CloseBehavior(CloseBehavior),
}

/// A labelled row whose control is one of several choice buttons.
struct ControlRow<'a> {
    label: String,
    description: String,
    focus: &'a FocusHandle,
    options: Vec<ChoiceOption>,
}

/// A labelled row whose control is a switch.
struct SwitchRow<'a> {
    switch_id: &'static str,
    label: String,
    description: String,
    checked: bool,
    disabled: bool,
    focus: &'a FocusHandle,
    toggle: Toggle,
}

/// The save a switch performs when its value changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Toggle {
    SftpPasteUpload,
    RestoreAllConnections,
    RestoreTerminalContent,
    ResumeAgentSessions,
}

impl Toggle {
    /// The one-field edit this switch writes.
    fn edit(self, checked: bool) -> GeneralSettingsEdit {
        match self {
            Self::SftpPasteUpload => GeneralSettingsEdit {
                sftp_paste_upload_enabled: Some(checked),
                ..GeneralSettingsEdit::default()
            },
            // The startup switch is the "all" mode of the restore mode the
            // reference page stores as a string.
            Self::RestoreAllConnections => GeneralSettingsEdit {
                startup_session_restore_mode: Some(
                    if checked { "all" } else { "active" }.to_string(),
                ),
                ..GeneralSettingsEdit::default()
            },
            Self::RestoreTerminalContent => GeneralSettingsEdit {
                restore_terminal_content: Some(checked),
                ..GeneralSettingsEdit::default()
            },
            Self::ResumeAgentSessions => GeneralSettingsEdit {
                resume_agent_sessions: Some(checked),
                ..GeneralSettingsEdit::default()
            },
        }
    }
}

impl GeneralSetting {
    /// Renders every General preference as one stack of four sections.
    pub(crate) fn section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(16.0));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, &error));
        }
        let system_integration = self
            .system_integration
            .update(cx, |section, cx| section.section(cx));
        section
            .child(self.language_section(values.language, cx))
            .child(self.sftp_section(values, window, cx))
            .child(self.startup_section(values, cx))
            .child(self.background_section(values, cx))
            .child(system_integration)
            .child(self.maintenance_section(cx))
    }

    fn language_section(&self, language: Language, cx: &mut Context<Self>) -> impl IntoElement {
        let section = div()
            .id(LANGUAGE_SECTION_ID)
            .debug_selector(|| LANGUAGE_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .track_focus(&self.language_focus)
            .child(self.header(
                LANGUAGES,
                keys::general::LANGUAGE_TITLE,
                Some(keys::general::LANGUAGE_DESCRIPTION),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .child(self.language_card(Language::En, language == Language::En, cx))
                    .child(self.language_card(Language::Zh, language == Language::Zh, cx)),
            );
        section.test_support()
    }

    fn language_card(
        &self,
        language: Language,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let id = language_selector(language);
        let native = language_native_label(language);
        let translated = self.text(cx, language_key(language));
        let aria = if translated == native {
            native.to_string()
        } else {
            format!("{native} ({translated})")
        };
        let mut labels = div().flex().flex_col().min_w_0().child(
            div()
                .truncate()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(native),
        );
        if translated != native {
            labels = labels.child(
                div()
                    .truncate()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(translated),
            );
        }
        let mut card =
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_1()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .min_w_0()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(
                    if active {
                        colors.primary
                    } else {
                        colors.border
                    },
                    1.0,
                ))
                .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
                .cursor_pointer()
                .role(Role::Button)
                .aria_selected(active)
                .aria_label(aria)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_choice(Choice::Language(language), cx)
                }))
                .child(labels);
        if active {
            card = card.child(div().flex_shrink_0().child(icon(
                CHECK,
                hsla(colors.primary, 1.0),
                14.0,
            )));
        } else {
            card = card.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        card.test_support()
    }

    fn sftp_section(
        &mut self,
        values: GeneralValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let section = div()
            .id(SFTP_SECTION_ID)
            .debug_selector(|| SFTP_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(self.header(
                FOLDER,
                keys::general::SFTP_TITLE,
                Some(keys::general::SFTP_DESC),
                cx,
            ))
            .child(self.start_directory_row(values.sftp_start_directory, cx))
            .child(self.switch_row(
                SwitchRow {
                    switch_id: SFTP_PASTE_UPLOAD_SWITCH_ID,
                    label: self.text(cx, keys::general::SFTP_PASTE_UPLOAD),
                    description: self.text(cx, keys::general::SFTP_PASTE_UPLOAD_DESC),
                    checked: values.sftp_paste_upload,
                    disabled: self.saving,
                    focus: &self.sftp_paste_focus,
                    toggle: Toggle::SftpPasteUpload,
                },
                cx,
            ))
            .child(self.transfer_rows(values, window, cx))
            .child(self.external_upload_row(values.sftp_external_upload_auto, cx));
        section.test_support()
    }

    fn start_directory_row(&self, current: SftpStartDirectory, cx: &mut Context<Self>) -> Div {
        let options = SFTP_START_CHOICES
            .into_iter()
            .map(|(directory, id, key)| ChoiceOption {
                id,
                label: self.text(cx, key),
                active: current == directory,
                choice: Choice::SftpStartDirectory(directory),
            })
            .collect();
        self.control_row(
            ControlRow {
                label: self.text(cx, keys::general::SFTP_START_DIRECTORY),
                description: self.text(cx, keys::general::SFTP_START_DIRECTORY_DESC),
                focus: &self.sftp_start_focus,
                options,
            },
            cx,
        )
    }

    fn external_upload_row(&self, automatic: bool, cx: &mut Context<Self>) -> Div {
        let options = EXTERNAL_UPLOAD_CHOICES
            .into_iter()
            .map(|(mode, id, key)| ChoiceOption {
                id,
                label: self.text(cx, key),
                active: automatic == (mode == "auto"),
                choice: Choice::ExternalUpload(mode),
            })
            .collect();
        self.control_row(
            ControlRow {
                label: self.text(cx, keys::general::SFTP_EXTERNAL_UPLOAD),
                description: self.text(cx, keys::general::SFTP_EXTERNAL_UPLOAD_DESC),
                focus: &self.sftp_external_focus,
                options,
            },
            cx,
        )
    }

    fn startup_section(&self, values: GeneralValues, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let section = div()
            .id(STARTUP_SECTION_ID)
            .debug_selector(|| STARTUP_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(self.header(APP_WINDOW, keys::general::STARTUP_TITLE, None, cx))
            .child(self.switch_row(
                SwitchRow {
                    switch_id: RESTORE_ALL_SWITCH_ID,
                    label: self.text(cx, keys::general::RESTORE_ALL_CONNECTIONS),
                    description: self.text(cx, keys::general::RESTORE_ALL_CONNECTIONS_DESC),
                    checked: values.restore_all_connections,
                    disabled: self.saving,
                    focus: &self.restore_all_focus,
                    toggle: Toggle::RestoreAllConnections,
                },
                cx,
            ))
            .child(self.switch_row(
                SwitchRow {
                    switch_id: RESTORE_CONTENT_SWITCH_ID,
                    label: self.text(cx, keys::general::RESTORE_TERMINAL_CONTENT),
                    description: self.text(cx, keys::general::RESTORE_TERMINAL_CONTENT_DESC),
                    checked: values.restore_terminal_content,
                    disabled: self.saving,
                    focus: &self.restore_content_focus,
                    toggle: Toggle::RestoreTerminalContent,
                },
                cx,
            ))
            .child(self.switch_row(
                SwitchRow {
                    switch_id: RESUME_AGENTS_SWITCH_ID,
                    label: self.text(cx, keys::general::RESUME_AGENT_SESSIONS),
                    description: self.text(cx, keys::general::RESUME_AGENT_SESSIONS_DESC),
                    checked: values.resume_agent_sessions,
                    disabled: self.saving,
                    focus: &self.resume_agents_focus,
                    toggle: Toggle::ResumeAgentSessions,
                },
                cx,
            ));
        section.test_support()
    }

    fn background_section(
        &self,
        values: GeneralValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let options = CLOSE_BEHAVIOR_CHOICES
            .into_iter()
            .map(|(behavior, id, key)| ChoiceOption {
                id,
                label: self.text(cx, key),
                active: values.close_behavior == behavior,
                choice: Choice::CloseBehavior(behavior),
            })
            .collect();
        let section = div()
            .id(BACKGROUND_SECTION_ID)
            .debug_selector(|| BACKGROUND_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(self.header(SETTINGS, keys::general::BACKGROUND_TITLE, None, cx))
            .child(self.control_row(
                ControlRow {
                    label: self.text(cx, keys::general::CLOSE_BEHAVIOR),
                    description: self.close_behavior_description(cx),
                    focus: &self.close_behavior_focus,
                    options,
                },
                cx,
            ));
        section.test_support()
    }

    /// The section heading: an icon, a title and an optional description.
    fn header(
        &self,
        glyph: &'static [u8],
        title_key: TranslationKey,
        description_key: Option<TranslationKey>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, title_key);
        let description = description_key.map(|key| self.text(cx, key));
        let mut column = div().flex().flex_col().gap(px(2.0)).min_w_0().child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(title),
        );
        if let Some(description) = description {
            column = column.child(
                div()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            );
        }
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(div().flex_shrink_0().mt(px(1.0)).child(icon(
                glyph,
                hsla(colors.muted_foreground, 1.0),
                16.0,
            )))
            .child(column)
    }

    fn control_row(&self, row: ControlRow<'_>, cx: &mut Context<Self>) -> Div {
        let mut segments = div()
            .flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .track_focus(row.focus);
        for option in row.options {
            segments = segments.child(self.segment(option, cx));
        }
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(self.field_label(row.label))
                    .child(segments),
            )
            .child(self.field_description(row.description))
    }

    fn segment(&self, option: ChoiceOption, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let ChoiceOption {
            id,
            label,
            active,
            choice,
        } = option;
        let text = label.clone();
        let mut segment = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .min_w_0()
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if active {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
            .cursor_pointer()
            .role(Role::Button)
            .aria_selected(active)
            .aria_label(label)
            .on_click(cx.listener(move |this, _, _, cx| this.apply_choice(choice, cx)))
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(if active {
                        FontWeight(500.0)
                    } else {
                        FontWeight(400.0)
                    })
                    .text_color(hsla(
                        if active {
                            colors.primary
                        } else {
                            colors.foreground
                        },
                        1.0,
                    ))
                    .child(text),
            );
        if active {
            segment = segment.child(div().flex_shrink_0().child(icon(
                CHECK,
                hsla(colors.primary, 1.0),
                14.0,
            )));
        } else {
            segment = segment.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        segment.test_support()
    }

    fn switch_row(&self, row: SwitchRow<'_>, cx: &mut Context<Self>) -> Div {
        let SwitchRow {
            switch_id,
            label,
            description,
            checked,
            disabled,
            focus,
            toggle,
        } = row;
        let entity = cx.entity().downgrade();
        let control = switch(
            switch_id,
            SwitchState {
                checked,
                disabled,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.apply_toggle(toggle, next, cx));
            },
        )
        .track_focus(focus)
        .flex_shrink_0()
        .debug_selector(move || switch_id.to_string())
        .accessibility_label(label.clone());
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.field_label(label))
                    .child(self.field_description(description)),
            )
            .child(control)
    }

    pub(super) fn field_label(&self, label: String) -> Div {
        let colors = self.theme.colors;
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label)
    }

    pub(super) fn field_description(&self, description: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description)
    }

    /// The close behavior description, with the tray-icon caveat Linux needs.
    fn close_behavior_description(&self, cx: &mut Context<Self>) -> String {
        let mut description = self.text(cx, keys::general::CLOSE_BEHAVIOR_DESC);
        if cfg!(target_os = "linux") {
            description.push(' ');
            description.push_str(&self.text(cx, keys::general::CLOSE_BEHAVIOR_LINUX_NOTE));
        }
        description
    }

    /// Runs the save a choice button selects.
    fn apply_choice(&mut self, choice: Choice, cx: &mut Context<Self>) {
        match choice {
            Choice::Language(language) => self.save_language(language, cx),
            Choice::SftpStartDirectory(directory) => self.save_edit(
                GeneralSettingsEdit {
                    sftp_start_directory: Some(directory.as_str().to_string()),
                    ..GeneralSettingsEdit::default()
                },
                cx,
            ),
            Choice::ExternalUpload(mode) => self.save_edit(
                GeneralSettingsEdit {
                    sftp_external_upload: Some(mode.to_string()),
                    ..GeneralSettingsEdit::default()
                },
                cx,
            ),
            Choice::CloseBehavior(behavior) => self.save_close_behavior(behavior, cx),
        }
    }

    /// Runs the one-field save a switch selects.
    fn apply_toggle(&mut self, toggle: Toggle, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(toggle.edit(checked), cx);
    }
}

/// The debug selector of a language card.
fn language_selector(language: Language) -> &'static str {
    match language {
        Language::En => LANGUAGE_EN_ID,
        Language::Zh => LANGUAGE_ZH_ID,
    }
}

/// The catalogue key that translates a language's name.
fn language_key(language: Language) -> TranslationKey {
    match language {
        Language::En => keys::general::LANGUAGE_EN,
        Language::Zh => keys::general::LANGUAGE_ZH,
    }
}

/// The language's own name, which never changes with the interface language.
fn language_native_label(language: Language) -> &'static str {
    match language {
        Language::En => "English",
        Language::Zh => "中文",
    }
}

/// The banner that shows a failed write above the sections.
fn error_banner(theme: Theme, message: &str) -> impl IntoElement {
    let colors = theme.colors;
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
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
        .test_support()
}
