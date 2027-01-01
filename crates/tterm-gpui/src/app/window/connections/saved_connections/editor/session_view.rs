//! The editor's session-customization block.
//!
//! A saved SSH connection can color its own terminal, pick a keyword highlight
//! set, type a login script, and choose whether shell integration, session
//! logging, the SFTP start directory and the tab icon follow the app settings.
//! Every choice is optional: an empty or `None` value follows the app, and a
//! value this build does not offer (a theme, highlight set or icon installed
//! later) keeps its place, so opening and saving the form never drops it.

use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::config::keyword_highlight::KeywordHighlightConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::theme::types::PRESET_THEME_IDS;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::SavedConnectionsUi;
use super::super::profile::DEFAULT_HIGHLIGHT_SET;
use super::Editor;
#[cfg(test)]
use super::EditorField;
use super::state::SessionEditorState;
use super::view::{field_hint, labeled_control, section_label};

mod tab_icon_field;

pub(super) const EDITOR_SESSION_ID: &str = "saved-connections-editor-session";
pub(super) const EDITOR_TERMINAL_THEME_ID: &str = "saved-connections-editor-terminal-theme";
pub(super) const EDITOR_TERMINAL_THEME_DESC_ID: &str =
    "saved-connections-editor-terminal-theme-desc";
pub(super) const EDITOR_HIGHLIGHT_SET_ID: &str = "saved-connections-editor-highlight-set";
pub(super) const EDITOR_HIGHLIGHT_SET_DESC_ID: &str = "saved-connections-editor-highlight-set-desc";
pub(super) const EDITOR_LOGIN_SCRIPT_ID: &str = "saved-connections-editor-login-script";
pub(super) const EDITOR_LOGIN_SCRIPT_DESC_ID: &str = "saved-connections-editor-login-script-desc";
pub(super) const EDITOR_SHELL_INTEGRATION_ID: &str = "saved-connections-editor-shell-integration";
pub(super) const EDITOR_SHELL_INTEGRATION_DESC_ID: &str =
    "saved-connections-editor-shell-integration-desc";
pub(super) const EDITOR_SESSION_LOG_ID: &str = "saved-connections-editor-session-log";
pub(super) const EDITOR_SESSION_LOG_DESC_ID: &str = "saved-connections-editor-session-log-desc";
pub(super) const EDITOR_SFTP_START_DIRECTORY_ID: &str =
    "saved-connections-editor-sftp-start-directory";
pub(super) const EDITOR_SFTP_START_DIRECTORY_DESC_ID: &str =
    "saved-connections-editor-sftp-start-directory-desc";
pub(super) const EDITOR_TAB_ICON_ID: &str = "saved-connections-editor-tab-icon";
/// The hint that every tab of the connection shows the same icon.
pub(super) const EDITOR_TAB_ICON_DESC_ID: &str = "saved-connections-editor-tab-icon-desc";
/// The button that shows and hides the icon picker.
pub(super) const EDITOR_TAB_ICON_TOGGLE_ID: &str = "saved-connections-editor-tab-icon-toggle";
/// The box the expanded picker draws in.
pub(super) const EDITOR_TAB_ICON_PICKER_ID: &str = "saved-connections-editor-tab-icon-picker";

/// The chip id of the follow-the-app choice; the empty id has no selector.
const FOLLOW_APP_CHOICE: &str = "follow";
/// The highlight set id that turns highlighting off.
const HIGHLIGHT_SET_OFF: &str = "off";
/// The prefix the picker's own selectors start with, which matches
/// [`EDITOR_TAB_ICON_ID`] so a test finds every option under the field.
const TAB_ICON_PREFIX: &str = EDITOR_TAB_ICON_ID;
/// The size the preview row draws the chosen icon at.
const TAB_ICON_PREVIEW: f32 = 16.0;

/// The enum-like session choices the form shows as rows of chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SessionOption {
    ShellIntegration,
    SessionLog,
    SftpStartDirectory,
}

/// One chip of an option field: the stored value, the chip id and its label.
type SessionOptionChoice = (Option<&'static str>, &'static str, TranslationKey);

/// One option field: its labels, its chips and the values they store.
struct SessionOptionField {
    id: &'static str,
    label: TranslationKey,
    description_id: &'static str,
    description: TranslationKey,
    option: SessionOption,
    choices: &'static [SessionOptionChoice],
}

const SHELL_INTEGRATION_FIELD: SessionOptionField = SessionOptionField {
    id: EDITOR_SHELL_INTEGRATION_ID,
    label: keys::CONNECTION_SHELL_INTEGRATION_MODE,
    description_id: EDITOR_SHELL_INTEGRATION_DESC_ID,
    description: keys::CONNECTION_SHELL_INTEGRATION_MODE_DESC,
    option: SessionOption::ShellIntegration,
    choices: &[
        (
            None,
            "default",
            keys::CONNECTION_SHELL_INTEGRATION_OPTION_DEFAULT,
        ),
        (
            Some("on"),
            "on",
            keys::CONNECTION_SHELL_INTEGRATION_OPTION_ON,
        ),
        (
            Some("off"),
            "off",
            keys::CONNECTION_SHELL_INTEGRATION_OPTION_OFF,
        ),
    ],
};

const SESSION_LOG_FIELD: SessionOptionField = SessionOptionField {
    id: EDITOR_SESSION_LOG_ID,
    label: keys::CONNECTION_SESSION_LOG,
    description_id: EDITOR_SESSION_LOG_DESC_ID,
    description: keys::CONNECTION_SESSION_LOG_DESC,
    option: SessionOption::SessionLog,
    choices: &[
        (None, "default", keys::CONNECTION_SESSION_LOG_OPTION_DEFAULT),
        (
            Some("always"),
            "always",
            keys::CONNECTION_SESSION_LOG_OPTION_ALWAYS,
        ),
        (
            Some("never"),
            "never",
            keys::CONNECTION_SESSION_LOG_OPTION_NEVER,
        ),
    ],
};

const SFTP_START_FIELD: SessionOptionField = SessionOptionField {
    id: EDITOR_SFTP_START_DIRECTORY_ID,
    label: keys::CONNECTION_SFTP_START_DIRECTORY,
    description_id: EDITOR_SFTP_START_DIRECTORY_DESC_ID,
    description: keys::CONNECTION_SFTP_START_DIRECTORY_DESC,
    option: SessionOption::SftpStartDirectory,
    choices: &[
        (
            None,
            "default",
            keys::CONNECTION_SFTP_START_DIRECTORY_DEFAULT,
        ),
        (Some("home"), "home", keys::SFTP_START_DIRECTORY_HOME),
        (Some("last"), "last", keys::SFTP_START_DIRECTORY_LAST),
        (
            Some("terminal"),
            "terminal",
            keys::SFTP_START_DIRECTORY_TERMINAL,
        ),
    ],
};

impl SessionOption {
    /// The value the block holds, as its chip id.
    fn current(self, session: &SessionEditorState) -> Option<String> {
        match self {
            Self::ShellIntegration => session
                .ssh_shell_integration
                .map(|on| if on { "on" } else { "off" }.to_string()),
            Self::SessionLog => session.session_log.clone(),
            Self::SftpStartDirectory => session.sftp_start_directory.clone(),
        }
    }

    /// Stores one choice, or follows the app setting for `None`.
    fn apply(self, session: &mut SessionEditorState, value: Option<&str>) {
        match self {
            Self::ShellIntegration => {
                session.ssh_shell_integration = match value {
                    Some("on") => Some(true),
                    Some("off") => Some(false),
                    _ => None,
                };
            }
            Self::SessionLog => session.session_log = value.map(str::to_string),
            Self::SftpStartDirectory => session.sftp_start_directory = value.map(str::to_string),
        }
    }
}

impl SavedConnectionsUi {
    /// The selector of one theme chip.
    pub(super) fn theme_choice_id(theme_id: &str) -> String {
        format!("saved-connections-editor-theme-{theme_id}")
    }

    /// The selector of one keyword highlight set chip.
    pub(super) fn highlight_choice_id(set_id: &str) -> String {
        format!("saved-connections-editor-highlight-{set_id}")
    }

    /// The selector of one chip of an option field.
    pub(super) fn session_option_choice_id(option: SessionOption, choice: &str) -> String {
        let prefix = match option {
            SessionOption::ShellIntegration => "saved-connections-editor-shell-integration",
            SessionOption::SessionLog => "saved-connections-editor-session-log",
            SessionOption::SftpStartDirectory => "saved-connections-editor-sftp-start",
        };
        format!("{prefix}-{choice}")
    }

    /// The selector of one icon option of the picker.
    #[cfg(test)]
    pub(super) fn tab_icon_choice_id(icon: &str) -> String {
        format!("{TAB_ICON_PREFIX}-icon-{icon}")
    }

    /// The selector of one swatch of the picker's color row.
    #[cfg(test)]
    pub(super) fn tab_icon_color_id(color: &str) -> String {
        format!("{TAB_ICON_PREFIX}-color-{color}")
    }

    /// The selector of the picker's whole color section.
    #[cfg(test)]
    pub(super) fn tab_icon_color_section_id() -> String {
        format!("{TAB_ICON_PREFIX}-color-section")
    }

    /// The selector of the button that drops the chosen icon.
    #[cfg(test)]
    pub(super) fn tab_icon_reset_id() -> String {
        format!("{TAB_ICON_PREFIX}-reset")
    }

    /// The session choices below the connection options, in the left column.
    pub(super) fn editor_session_section(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .id(EDITOR_SESSION_ID)
            .debug_selector(|| EDITOR_SESSION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(self.session_theme_field(cx, editor))
            .child(self.session_highlight_field(cx, editor))
            .child(self.session_login_script_field(cx, editor))
            .child(self.session_option_field(cx, editor, &SHELL_INTEGRATION_FIELD))
            .child(self.session_option_field(cx, editor, &SESSION_LOG_FIELD))
            .child(self.session_option_field(cx, editor, &SFTP_START_FIELD))
            .child(self.session_tab_icon_field(cx, editor))
    }

    /// The session choices a serial connection shares with an SSH one: its
    /// own terminal colors, keyword highlights and logging. A port has no login
    /// script, shell integration or SFTP directory.
    pub(super) fn editor_serial_session_section(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .id(EDITOR_SESSION_ID)
            .debug_selector(|| EDITOR_SESSION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(self.session_theme_field(cx, editor))
            .child(self.session_highlight_field(cx, editor))
            .child(self.session_option_field(cx, editor, &SESSION_LOG_FIELD))
    }

    /// The connection's own terminal theme, or the app theme.
    fn session_theme_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let disabled = session_controls_disabled(editor);
        let label = self.text(cx, keys::CONNECTION_TERMINAL_THEME);
        let current = editor.session.terminal_theme.trim().to_string();
        let follow = self.text(cx, keys::CONNECTION_TERMINAL_THEME_FOLLOW_APP);
        let mut row = div().flex().flex_wrap().gap(px(6.0)).child(choice_chip(
            Self::theme_choice_id(FOLLOW_APP_CHOICE),
            follow,
            current.is_empty(),
            disabled,
            theme,
            cx.listener(|this, _, _, cx| {
                this.set_editor_session_theme(String::new(), cx);
            }),
        ));
        for preset in PRESET_THEME_IDS {
            row = row.child(choice_chip(
                Self::theme_choice_id(preset),
                self.text(cx, preset_theme_key(preset)),
                current == preset,
                disabled,
                theme,
                cx.listener(move |this, _, _, cx| {
                    this.set_editor_session_theme(preset.to_string(), cx);
                }),
            ));
        }
        // A theme installed after this build still shows as the chosen one.
        if !current.is_empty() && !PRESET_THEME_IDS.contains(&current.as_str()) {
            let keep = current.clone();
            row = row.child(choice_chip(
                Self::theme_choice_id(&current),
                current,
                true,
                disabled,
                theme,
                cx.listener(move |this, _, _, cx| {
                    this.set_editor_session_theme(keep.clone(), cx);
                }),
            ));
        }
        let description = self.text(cx, keys::CONNECTION_TERMINAL_THEME_DESC);
        self.session_field(
            EDITOR_TERMINAL_THEME_ID,
            label,
            row,
            EDITOR_TERMINAL_THEME_DESC_ID,
            description,
        )
    }

    /// The keyword highlight set that colors this connection's output.
    fn session_highlight_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let disabled = session_controls_disabled(editor);
        let label = self.text(cx, keys::CONNECTION_HIGHLIGHT_SET);
        let current = editor.session.highlight_set.trim().to_string();
        let config = self.highlight_config(cx);
        let sets = config.sets.clone().unwrap_or_default();
        let default_label = highlight_default_label(self, cx, &config);
        let mut row = div().flex().flex_wrap().gap(px(6.0)).child(choice_chip(
            Self::highlight_choice_id(DEFAULT_HIGHLIGHT_SET),
            default_label,
            current == DEFAULT_HIGHLIGHT_SET,
            disabled,
            theme,
            cx.listener(|this, _, _, cx| {
                this.set_editor_highlight_set(DEFAULT_HIGHLIGHT_SET.to_string(), cx);
            }),
        ));
        for set in &sets {
            let id = set.id.clone();
            let set_label = if set.name.trim().is_empty() {
                set.id.clone()
            } else {
                set.name.clone()
            };
            row = row.child(choice_chip(
                Self::highlight_choice_id(&id),
                set_label,
                current == set.id,
                disabled,
                theme,
                cx.listener(move |this, _, _, cx| {
                    this.set_editor_highlight_set(id.clone(), cx);
                }),
            ));
        }
        row = row.child(choice_chip(
            Self::highlight_choice_id(HIGHLIGHT_SET_OFF),
            self.text(cx, keys::CONNECTION_HIGHLIGHT_SET_OFF),
            current == HIGHLIGHT_SET_OFF,
            disabled,
            theme,
            cx.listener(|this, _, _, cx| {
                this.set_editor_highlight_set(HIGHLIGHT_SET_OFF.to_string(), cx);
            }),
        ));
        // A set deleted since keeps its place until another choice is made.
        let known = current == DEFAULT_HIGHLIGHT_SET
            || current == HIGHLIGHT_SET_OFF
            || sets.iter().any(|set| set.id == current);
        if !known && !current.is_empty() {
            let keep = current.clone();
            row = row.child(choice_chip(
                Self::highlight_choice_id(&current),
                current,
                true,
                disabled,
                theme,
                cx.listener(move |this, _, _, cx| {
                    this.set_editor_highlight_set(keep.clone(), cx);
                }),
            ));
        }
        let description = self.text(cx, keys::CONNECTION_HIGHLIGHT_SET_DESC);
        self.session_field(
            EDITOR_HIGHLIGHT_SET_ID,
            label,
            row,
            EDITOR_HIGHLIGHT_SET_DESC_ID,
            description,
        )
    }

    /// The commands typed into the shell once it is ready.
    pub(super) fn session_login_script_field(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Div {
        let theme = self.theme;
        let local = editor.kind == super::super::profile::ProfileKind::Local;
        let label = self.text(
            cx,
            if local {
                keys::LOCAL_START_COMMANDS
            } else {
                keys::CONNECTION_LOGIN_SCRIPT
            },
        );
        let description = self.text(
            cx,
            if local {
                keys::LOCAL_START_COMMANDS_DESC
            } else {
                keys::CONNECTION_LOGIN_SCRIPT_DESC
            },
        );
        let input = div()
            .h(px(72.0))
            .w_full()
            .border_1()
            .border_color(hsla(theme.colors.input, 1.0))
            .rounded(px(6.0))
            .child(
                Textarea::new(&editor.session.login_script)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .p(px(8.0))
                    .text_size(px(12.0))
                    .text_color(hsla(theme.colors.foreground, 1.0)),
            )
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(labeled_control(EDITOR_LOGIN_SCRIPT_ID, label, input, theme))
            .child(field_hint(EDITOR_LOGIN_SCRIPT_DESC_ID, description, theme))
    }

    /// A field of three or four chips that store one optional value.
    fn session_option_field(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        field: &SessionOptionField,
    ) -> Div {
        let theme = self.theme;
        let disabled = session_controls_disabled(editor);
        let current = field.option.current(&editor.session);
        let option = field.option;
        let mut row = div().flex().flex_wrap().gap(px(6.0));
        for (value, id, label) in field.choices {
            row = row.child(choice_chip(
                Self::session_option_choice_id(option, id),
                self.text(cx, *label),
                current.as_deref() == *value,
                disabled,
                theme,
                cx.listener(move |this, _, _, cx| {
                    this.set_editor_session_option(option, *value, cx);
                }),
            ));
        }
        let description = self.text(cx, field.description);
        self.session_field(
            field.id,
            self.text(cx, field.label),
            row,
            field.description_id,
            description,
        )
    }

    /// A labeled field with its chips and its description.
    fn session_field(
        &self,
        id: &'static str,
        label: String,
        chips: Div,
        description_id: &'static str,
        description: String,
    ) -> Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, label))
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .child(chips),
            )
            .child(field_hint(description_id, description, theme))
    }

    /// The highlight settings this window's configuration currently holds.
    ///
    /// The picker has no configuration of its own; the workspace owns the
    /// snapshot the settings page writes, so the list follows that.
    fn highlight_config(&self, cx: &App) -> KeywordHighlightConfig {
        self.workspace
            .upgrade()
            .map(|workspace| {
                workspace
                    .read(cx)
                    .factory
                    .config
                    .read(cx)
                    .config()
                    .keyword_highlight
                    .clone()
            })
            .unwrap_or_default()
    }

    /// Selects a terminal theme for this connection; empty follows the app.
    pub(super) fn set_editor_session_theme(&mut self, theme: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if session_controls_disabled(editor) {
            return;
        }
        editor.session.terminal_theme = theme;
        cx.notify();
    }

    /// Selects the keyword highlight set for this connection.
    pub(super) fn set_editor_highlight_set(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if session_controls_disabled(editor) {
            return;
        }
        editor.session.highlight_set = id;
        cx.notify();
    }

    /// Stores one option choice, or follows the app setting for `None`.
    pub(super) fn set_editor_session_option(
        &mut self,
        option: SessionOption,
        value: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if session_controls_disabled(editor) {
            return;
        }
        option.apply(&mut editor.session, value);
        cx.notify();
    }

    /// The text of the login script's field, so a test can read it back.
    #[cfg(test)]
    pub(super) fn editor_login_script_for_test(&self, cx: &App) -> Option<String> {
        self.editor
            .as_ref()
            .map(|editor| editor.session.login_script.read(cx).value().to_string())
    }

    /// Whether the keyboard is in one of the editor's fields.
    #[cfg(test)]
    pub(super) fn editor_field_focused_for_test(
        &self,
        field: EditorField,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            editor
                .field_input(field)
                .read(cx)
                .presentation()
                .focus_handle()
                .is_focused(window)
        })
    }
}

/// Whether the session choices wait for a load or a save to finish.
fn session_controls_disabled(editor: &Editor) -> bool {
    editor.saving || editor.loading || editor.load_failed
}

/// One chip of a session choice, filled while it is the selected one.
fn choice_chip(
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let selector = id.clone();
    let aria_label = label.clone();
    button(
        id,
        label,
        if selected {
            Variant::Default
        } else {
            Variant::Outline
        },
        ButtonSize::Xs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(aria_label)
    .aria_selected(selected)
    .when(!disabled, |chip| chip.on_click(on_click))
}

/// The catalogue key of one preset theme's name.
fn preset_theme_key(theme_id: &str) -> TranslationKey {
    match theme_id {
        "light" => keys::THEME_LIGHT,
        "ocean" => keys::THEME_OCEAN,
        "forest" => keys::THEME_FOREST,
        "sunset" => keys::THEME_SUNSET,
        "ubuntu" => keys::THEME_UBUNTU,
        _ => keys::THEME_DEFAULT,
    }
}

/// The default-set chip's label, naming the set the app defaults to.
fn highlight_default_label(
    picker: &SavedConnectionsUi,
    cx: &App,
    config: &KeywordHighlightConfig,
) -> String {
    let sets = config.sets.as_deref().unwrap_or_default();
    let name = sets
        .iter()
        .find(|set| set.id == config.default_set)
        .map(|set| set.name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(config.default_set.as_str())
        .to_string();
    picker.text_with(
        cx,
        keys::CONNECTION_HIGHLIGHT_SET_DEFAULT,
        &[("name", ArgumentValue::Text(&name))],
    )
}
