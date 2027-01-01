//! The saved SSH connection editor dialog: its shell and the left column.
//!
//! The dialog has a fixed height with a scrolling body, so the footer's Save
//! and Cancel stay reachable however many sign-in options the selected method
//! shows. The body is two columns: the address, the group and the connection
//! options on the left, the sign-in method and its credentials in
//! [`super::auth_view`] on the right.

use std::collections::BTreeSet;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, Entity, FontWeight, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_shadow, modal_surface, modal_width,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::profile::{
    DEFAULT_KEEPALIVE_COUNT_MAX, DEFAULT_KEEPALIVE_INTERVAL_SECS, ProfileKind, TERMINAL_ENCODINGS,
};
use super::super::view::status_line;
use super::super::{
    EDITOR_CANCEL_ID, EDITOR_DIALOG_ID, EDITOR_ERROR_ID, EDITOR_HOST_ID, EDITOR_LOADING_ID,
    EDITOR_NAME_ID, EDITOR_PORT_ID, EDITOR_SAVE_ID, EDITOR_USERNAME_ID, SavedConnectionsUi,
};
use super::{
    EDITOR_ENCODING_DESC_ID, EDITOR_ENCODING_ID, EDITOR_GROUP_ID, EDITOR_GROUP_OPTION_PREFIX,
    EDITOR_KEEPALIVE_COUNT_ID, EDITOR_KEEPALIVE_DESC_ID, EDITOR_KEEPALIVE_INTERVAL_ID,
    EDITOR_SAVE_AND_CONNECT_ID, Editor, EditorField, encoding_option_id,
};

/// The scrolling body, which the tests scroll to reach the session choices.
pub(super) const EDITOR_BODY_ID: &str = "saved-connections-editor-body";

const DIALOG_WIDTH: f32 = 780.0;
const DIALOG_HEIGHT: f32 = 720.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;
const COLUMN_GAP: f32 = 20.0;
const ROW_GAP: f32 = 12.0;
const PORT_WIDTH: f32 = 104.0;

impl SavedConnectionsUi {
    /// The editor replaces the picker body inside the same modal layer.
    pub(in crate::app::window::connections::saved_connections) fn editor_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(editor) = self.editor.as_ref() else {
            return div().id(EDITOR_DIALOG_ID);
        };
        let theme = self.theme;
        let viewport = window.viewport_size();
        let colors = theme.colors;
        let title = if editor.duplicate {
            self.text(cx, keys::connection::PROFILES_COPY_TITLE)
        } else if editor.id.is_some() {
            self.text(cx, keys::PROFILES_EDIT_TITLE)
        } else {
            self.text(cx, keys::PROFILES_NEW_CONNECTION)
        };
        let description = if editor.kind.is_plain_tcp() {
            self.text(cx, keys::serial::NETWORK_DESCRIPTION)
        } else if editor.kind == ProfileKind::Local {
            self.text(cx, keys::LOCAL_START_DIRECTORY_DESC)
        } else if editor.kind == ProfileKind::Serial {
            self.text(cx, keys::serial::EDITOR_DESCRIPTION)
        } else {
            self.text(cx, keys::SAVED_CONNECTIONS_EDITOR_DESCRIPTION)
        };
        let dialog = div()
            .id(EDITOR_DIALOG_ID)
            .debug_selector(|| EDITOR_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .aria_description(description.clone())
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, DIALOG_HEIGHT))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                cx.stop_propagation()
            })
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            );
        dialog
            .child(self.editor_content(window, cx, editor))
            .child(self.editor_footer(cx, editor))
    }

    /// The loading, failed or editable content above the footer.
    fn editor_content(&self, window: &Window, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let colors = self.theme.colors;
        let mut content = div().flex_1().min_h_0().flex().flex_col().gap(px(ROW_GAP));
        if editor.loading {
            return content.child(status_line(
                EDITOR_LOADING_ID,
                self.text(cx, keys::SAVED_CONNECTIONS_LOADING_EDITOR),
                colors.muted_foreground,
                Role::Status,
            ));
        }
        if let Some(error) = &editor.error {
            content = content.child(status_line(
                EDITOR_ERROR_ID,
                error.clone(),
                colors.destructive,
                Role::Status,
            ));
        }
        if editor.load_failed {
            return content;
        }
        content = content.children(self.editor_test_banner(cx, editor));
        content.child(self.editor_body(window, cx, editor))
    }

    /// The scrolling body, split into the connection and the sign-in column.
    /// A serial form has one column: a port has no sign-in method.
    fn editor_body(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> ScrollContainer {
        let columns = if editor.kind.is_plain_tcp() {
            self.editor_connection_column(window, cx, editor)
                .into_any_element()
        } else if editor.kind == ProfileKind::Local {
            self.local_columns(cx, editor).into_any_element()
        } else if editor.kind == ProfileKind::Serial {
            self.serial_editor_columns(cx, editor).into_any_element()
        } else {
            div()
                .flex()
                .items_start()
                .gap(px(COLUMN_GAP))
                .child(self.editor_connection_column(window, cx, editor))
                .child(self.editor_auth_column(window, cx, editor))
                .into_any_element()
        };
        let body = div()
            .id(EDITOR_BODY_ID)
            .debug_selector(|| EDITOR_BODY_ID.to_string())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(ROW_GAP))
            .child(self.editor_kind_switcher(cx, editor))
            .child(columns);
        ScrollContainer::with_tracked_vertical_scrollbar(EDITOR_BODY_ID, &editor.body_scroll, body)
    }

    /// The address, the group and the options every sign-in method shares.
    fn editor_connection_column(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Div {
        let theme = self.theme;
        let name_label = self.text(cx, keys::CONNECTION_TITLE);
        let host_label = self.text(cx, keys::CONNECTION_HOST);
        let port_label = self.text(cx, keys::CONNECTION_PORT);
        let username_label = self.text(cx, keys::CONNECTION_USERNAME);
        let address = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(ROW_GAP))
            .child(labeled_input(
                EDITOR_NAME_ID,
                name_label,
                &editor.name,
                theme,
            ))
            .child(self.group_field(cx, editor))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(div().min_w_0().flex_1().child(labeled_input(
                        EDITOR_HOST_ID,
                        host_label,
                        &editor.host,
                        theme,
                    )))
                    .child(div().w(px(PORT_WIDTH)).child(labeled_input(
                        EDITOR_PORT_ID,
                        port_label,
                        &editor.port,
                        theme,
                    ))),
            );
        if editor.kind.is_plain_tcp() {
            let description = self.text(cx, keys::serial::ENCODING_DESC);
            return address
                .child(self.encoding_field_with(cx, editor, description))
                .child(self.editor_serial_session_section(cx, editor));
        }
        address
            .child(labeled_input(
                EDITOR_USERNAME_ID,
                username_label,
                &editor.username,
                theme,
            ))
            .child(self.keepalive_fields(cx, editor))
            .child(self.encoding_field(cx, editor))
            .child(self.editor_jump_hosts_section(cx, editor, window))
            .child(self.editor_proxy_section(cx, editor))
            .child(self.editor_session_section(cx, editor))
            .child(self.editor_mcp_access_section(cx, editor))
    }

    /// The group path field and the existing groups that match what it holds.
    pub(super) fn group_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::CONNECTION_GROUP);
        let mut field = div().flex().flex_col().gap(px(6.0)).child(labeled_input(
            EDITOR_GROUP_ID,
            label,
            editor.field_input(EditorField::Group),
            theme,
        ));
        if editor.saving {
            return field;
        }
        let suggestions = self.matching_groups(cx, editor);
        if suggestions.is_empty() {
            return field;
        }
        let mut chips = div().flex().flex_wrap().gap(px(6.0));
        for (index, path) in suggestions.into_iter().enumerate() {
            let id = format!("{EDITOR_GROUP_OPTION_PREFIX}{index}");
            let selector = id.clone();
            let chip_label = path.clone();
            chips = chips.child(
                button(
                    id,
                    chip_label.clone(),
                    Variant::Outline,
                    ButtonSize::Xs,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(chip_label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_editor_group_path(path.clone(), window, cx);
                })),
            );
        }
        field = field.child(chips);
        field
    }

    /// The unique saved group paths that contain the typed text, sorted.
    fn matching_groups(&self, cx: &App, editor: &Editor) -> Vec<String> {
        let typed = editor.group_path.read(cx).value().trim().to_lowercase();
        let mut paths = BTreeSet::new();
        for profile in &self.profiles {
            if let Some(path) = profile
                .group_path
                .as_deref()
                .map(str::trim)
                .filter(|path| !path.is_empty())
            {
                paths.insert(path.to_string());
            }
        }
        paths
            .into_iter()
            .filter(|path| path.to_lowercase().contains(&typed))
            .filter(|path| path.to_lowercase() != typed)
            .collect()
    }

    /// The keepalive interval and miss count, with the timeout they add up to.
    fn keepalive_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let colors = theme.colors;
        let interval_label = self.text(cx, keys::CONNECTION_KEEPALIVE_INTERVAL);
        let count_label = self.text(cx, keys::CONNECTION_KEEPALIVE_COUNT_MAX);
        let description = keepalive_description(self, cx, editor);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(div().min_w_0().flex_1().child(labeled_input(
                        EDITOR_KEEPALIVE_INTERVAL_ID,
                        interval_label,
                        editor.field_input(EditorField::KeepaliveInterval),
                        theme,
                    )))
                    .child(div().w(px(PORT_WIDTH)).child(labeled_input(
                        EDITOR_KEEPALIVE_COUNT_ID,
                        count_label,
                        editor.field_input(EditorField::KeepaliveCount),
                        theme,
                    ))),
            )
            .child(
                div()
                    .id(EDITOR_KEEPALIVE_DESC_ID)
                    .debug_selector(|| EDITOR_KEEPALIVE_DESC_ID.to_string())
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
    }

    /// One chip per charset the backend resolves, with the selected one filled.
    fn encoding_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let description = self.text(cx, keys::CONNECTION_ENCODING_DESC);
        self.encoding_field_with(cx, editor, description)
    }

    /// The charset chips with the description the form's kind gives them.
    pub(super) fn encoding_field_with(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        description: String,
    ) -> Div {
        let theme = self.theme;
        let colors = theme.colors;
        let label = self.text(cx, keys::CONNECTION_ENCODING);
        let disabled = editor.saving;
        let mut chips = div()
            .id(EDITOR_ENCODING_ID)
            .debug_selector(|| EDITOR_ENCODING_ID.to_string())
            .flex()
            .flex_wrap()
            .gap(px(6.0));
        for encoding in TERMINAL_ENCODINGS {
            let selected = editor.encoding == encoding;
            let id = encoding_option_id(encoding);
            let chip_label = self.text(cx, encoding_key(encoding));
            let selector = id.clone();
            chips = chips.child(
                button(
                    id,
                    chip_label.clone(),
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
                .aria_label(chip_label)
                .aria_selected(selected)
                .when(!disabled, |chip| {
                    chip.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_editor_encoding(encoding.to_string(), cx);
                    }))
                }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, label))
            .child(chips)
            .child(
                div()
                    .id(EDITOR_ENCODING_DESC_ID)
                    .debug_selector(|| EDITOR_ENCODING_DESC_ID.to_string())
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
    }

    fn editor_footer(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let save = if editor.saving {
            self.text(cx, keys::SAVED_CONNECTIONS_SAVING)
        } else {
            self.text(cx, keys::CONNECTION_SAVE)
        };
        let save_disabled = editor.saving || editor.loading || editor.load_failed;
        // A new or copied profile also offers to connect as soon as it is
        // stored; editing never opens another tab.
        let cancel_button = button(
            EDITOR_CANCEL_ID,
            cancel.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled: editor.saving,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel)
        .when(!editor.saving, |cancel_button| {
            cancel_button.on_click(cx.listener(|this, _, window, cx| {
                this.cancel_editor(window, cx);
            }))
        });
        let save_button = button(
            EDITOR_SAVE_ID,
            save.clone(),
            if editor.id.is_none() || editor.source_tab.is_some() {
                Variant::Outline
            } else {
                Variant::Default
            },
            ButtonSize::Default,
            ButtonState {
                disabled: save_disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_SAVE_ID.to_string())
        .role(Role::Button)
        .aria_label(save)
        .when(!save_disabled, |save_button| {
            save_button.on_click(cx.listener(|this, _, window, cx| {
                this.submit_editor(window, cx);
            }))
        });
        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(cancel_button)
            .child(save_button);
        if editor.id.is_none() || editor.source_tab.is_some() {
            let connect_label = self.text(
                cx,
                if editor.source_tab.is_some() {
                    keys::window::SAVE_AND_RECONNECT
                } else {
                    keys::connection::QUICK_CONNECT_SAVE_AND_CONNECT
                },
            );
            let connect_button = button(
                EDITOR_SAVE_AND_CONNECT_ID,
                connect_label.clone(),
                Variant::Default,
                ButtonSize::Default,
                ButtonState {
                    disabled: save_disabled,
                    ..ButtonState::default()
                },
                theme,
            )
            .debug_selector(|| EDITOR_SAVE_AND_CONNECT_ID.to_string())
            .role(Role::Button)
            .aria_label(connect_label)
            .when(!save_disabled, |connect_button| {
                connect_button.on_click(cx.listener(|this, _, window, cx| {
                    this.submit_editor_and_connect(window, cx);
                }))
            });
            actions = actions.child(connect_button);
        }
        // A serial port is tested by opening it; the SSH connection test has
        // nothing to dial for a port.
        let test = if editor.kind != ProfileKind::Ssh {
            div()
        } else {
            self.editor_test_button(cx, editor)
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(test)
            .child(actions)
    }
}

/// The catalogue key of one charset's chip label.
fn encoding_key(encoding: &str) -> TranslationKey {
    match encoding {
        "gbk" => keys::CONNECTION_ENCODING_GBK,
        "gb18030" => keys::CONNECTION_ENCODING_GB18030,
        "big5" => keys::CONNECTION_ENCODING_BIG5,
        "shift_jis" => keys::CONNECTION_ENCODING_SHIFT_JIS,
        "euc-jp" => keys::CONNECTION_ENCODING_EUC_JP,
        "euc-kr" => keys::CONNECTION_ENCODING_EUC_KR,
        "windows-1252" => keys::CONNECTION_ENCODING_WINDOWS_1252,
        "windows-1251" => keys::CONNECTION_ENCODING_WINDOWS_1251,
        "koi8-r" => keys::CONNECTION_ENCODING_KOI8_R,
        _ => keys::CONNECTION_ENCODING_UTF_8,
    }
}

/// The keepalive description with the numbers the fields currently hold.
fn keepalive_description(picker: &SavedConnectionsUi, cx: &App, editor: &Editor) -> String {
    let interval = keepalive_number(
        &editor.keepalive_interval.read(cx).value(),
        5,
        3600,
        DEFAULT_KEEPALIVE_INTERVAL_SECS,
    );
    let count = keepalive_number(
        &editor.keepalive_count.read(cx).value(),
        1,
        100,
        DEFAULT_KEEPALIVE_COUNT_MAX,
    );
    let arguments = [
        ("interval", ArgumentValue::Number(f64::from(interval))),
        ("count", ArgumentValue::Number(f64::from(count))),
        (
            "timeout",
            ArgumentValue::Number(f64::from(interval.saturating_mul(count))),
        ),
    ];
    picker.text_with(cx, keys::CONNECTION_KEEPALIVE_DESC, &arguments)
}

/// A keepalive field as saving reads it: a rounded positive number in range,
/// or the model's default when the text is blank or not a number.
fn keepalive_number(raw: &str, min: u32, max: u32, fallback: u32) -> u32 {
    match raw.trim().parse::<f64>() {
        Ok(value) if value.is_finite() && value > 0.0 => (value.round() as u32).clamp(min, max),
        _ => fallback,
    }
}

/// A small label above a control.
pub(super) fn section_label(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(text)
}

/// A field label above an input, with the input's debug selector on the group.
pub(super) fn labeled_input(
    id: &'static str,
    label: String,
    state: &Entity<InputState>,
    theme: Theme,
) -> Div {
    labeled_control(
        id,
        label,
        input(
            state,
            InputOptions {
                theme: Some(theme),
                ..InputOptions::default()
            },
        )
        .into_any_element(),
        theme,
    )
}

/// A field label above any control.
pub(super) fn labeled_control(
    id: &'static str,
    label: String,
    control: gpui_kit::AnyElement,
    theme: Theme,
) -> Div {
    let aria_label = label.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_label(theme, label))
        .child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .aria_label(aria_label)
                .child(control),
        )
}

/// A hint or an explanation under a field.
pub(super) fn field_hint(id: &'static str, text: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .aria_label(text.clone())
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// A bordered row with a switch, its label and its description.
pub(super) fn toggle_row(
    id: &'static str,
    label: String,
    description: String,
    checked: bool,
    disabled: bool,
    theme: Theme,
    on_change: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let colors = theme.colors;
    let switch_label = label.clone();
    let control = switch(
        id,
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        on_change,
    )
    .flex_shrink_0()
    .debug_selector(move || id.to_string())
    .accessibility_label(switch_label);
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .p(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .child(control)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight(500.0))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
}
