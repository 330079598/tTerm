//! Rendering for the Keyboard Shortcuts page: the header with the reset
//! action, the six action groups and the help text below them.
//!
//! Rows follow the reference page: the action's name with its conflict, error
//! or advisory hint below it, then the recorder and the two icon buttons. The
//! recorder shows the bound chords as key badges, or the unbound label, and a
//! recording row shows the listening label in the primary tint.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::{
    KEYMAP_ACTION_GROUPS, KeymapActionGroup, KeymapActionId, get_actions_by_group,
};
use tterm_core::keymap::chord::format_chord;
use tterm_core::keymap::config::{EffectiveKeymap, get_cli_conflict_hint};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{KEYBOARD, ROTATE_CCW, TRASH_2, TRIANGLE_ALERT, icon};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::{
    KEYMAP_HELP_ID, KEYMAP_RESET_ALL_ID, KeymapSetting, clear_id, conflict_id, error_id, group_id,
    record_id, restore_id,
};

/// The header section that carries the page title and the reset action.
const HEADER_SECTION_ID: &str = "keymap-header";

/// Tailwind's `amber-600` and `amber-400`, used by the advisory CLI hint.
const AMBER_600: Hsl = Hsl::new(32.0, 95.0, 44.0);
const AMBER_400: Hsl = Hsl::new(43.0, 96.0, 56.0);

/// The smallest a recorder stays so its badges and the recording label fit.
const RECORDER_MIN_WIDTH: f32 = 112.0;

/// The debug selector of one action's advisory CLI hint.
pub(crate) fn hint_id(action: KeymapActionId) -> String {
    format!("keymap-hint-{}", action.as_str())
}

impl KeymapSetting {
    /// Renders the page: its header, the six action groups and the help text.
    pub(crate) fn section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let typography = self.typography(cx);
        let effective = self.effective(cx);
        let mut section = div()
            .id(super::KEYMAP_SECTION_ID)
            .debug_selector(|| super::KEYMAP_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0))
            .track_focus(&self.focus_handle)
            .capture_key_down(cx.listener(|this, event, window, cx| {
                if this.handle_record_key(event, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, typography, &error));
        }
        section = section.child(self.header_section(typography, cx));
        for group in KEYMAP_ACTION_GROUPS {
            section = section.child(self.group_section(*group, &effective, typography, cx));
        }
        section.child(self.help_line(typography, cx))
    }

    /// The interface scale the page follows, from the saved configuration.
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    fn header_section(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let reset_label = self.text(cx, keys::keymap::RESET_OVERRIDES);
        let reset = button(
            KEYMAP_RESET_ALL_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| KEYMAP_RESET_ALL_ID.to_string())
        .role(Role::Button)
        .aria_label(reset_label.clone())
        .action_icon_if(!self.saving, ROTATE_CCW, hsla(colors.foreground, 1.0), 14.0)
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .child(reset_label),
        )
        .test_support();
        let mut reset = reset;
        if !self.saving {
            reset = reset.on_click(cx.listener(|this, _, _, cx| this.reset_all_overrides(cx)));
        }
        settings_section(
            SettingsSectionSpec {
                id: HEADER_SECTION_ID,
                icon: Some(KEYBOARD),
                title: self.text(cx, keys::keymap::TITLE),
                description: Some(self.text(cx, keys::keymap::DESCRIPTION)),
                theme: self.theme,
                typography,
            },
            vec![div().flex().justify_end().child(reset).into_any_element()],
        )
        .track_focus(&self.header_focus)
        .test_support()
    }

    fn group_section(
        &self,
        group: KeymapActionGroup,
        effective: &EffectiveKeymap,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let actions = get_actions_by_group(group);
        let last = actions.len().saturating_sub(1);
        let rows: Vec<AnyElement> = actions
            .iter()
            .enumerate()
            .map(|(index, action)| {
                self.action_row(*action, index == last, effective, typography, cx)
                    .into_any_element()
            })
            .collect();
        let list = div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .children(rows);
        settings_section(
            SettingsSectionSpec {
                id: group_id(group),
                icon: None,
                title: self.text(cx, keys::keymap::group_key(group)),
                description: None,
                theme: self.theme,
                typography,
            },
            vec![list.into_any_element()],
        )
        .test_support()
    }

    fn action_row(
        &self,
        action: KeymapActionId,
        last: bool,
        effective: &EffectiveKeymap,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let conflict = self
            .conflict
            .as_ref()
            .filter(|conflict| conflict.action_id == action);
        let number_required = self.recording_error == Some(action);
        let chords = effective
            .get(&action)
            .and_then(|chords| chords.clone())
            .unwrap_or_default();
        let hint = chords
            .iter()
            .find_map(|chord| get_cli_conflict_hint(chord, self.mac))
            .and_then(keys::keymap::cli_hint_key);
        let label = self.text(cx, keys::keymap::action_key(action));
        let (title_size, title_line) = typography.sm();
        let mut details = div().flex().flex_1().flex_col().min_w(px(0.0)).child(
            div()
                .text_size(title_size)
                .line_height(title_line)
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(label.clone()),
        );
        if let Some(conflict) = conflict {
            let owners = conflict
                .owners
                .iter()
                .map(|owner| self.text(cx, keys::keymap::action_key(*owner)))
                .collect::<Vec<_>>()
                .join(", ");
            let message =
                self.text_argument(cx, keys::keymap::CONFLICT_DESCRIPTION, "actions", &owners);
            details = details.child(alert_line(
                self.theme,
                typography,
                conflict_id(action),
                message,
            ));
        } else if number_required {
            details = details.child(alert_line(
                self.theme,
                typography,
                error_id(action),
                self.text(cx, keys::keymap::NUMBER_REQUIRED),
            ));
        } else if let Some(hint) = hint {
            details = details.child(cli_hint_line(
                self.theme,
                typography,
                hint_id(action),
                self.text(cx, hint),
            ));
        }
        let recorder = self.recorder(action, &chords, &label, typography, cx);
        let clear_label = self.text(cx, keys::keymap::CLEAR);
        let clear = icon_action(
            clear_id(action),
            clear_label,
            TRASH_2,
            self.saving,
            self.theme,
            cx.listener(move |this, _, _, cx| this.clear_binding(action, cx)),
        );
        let restore_label = self.text(cx, keys::keymap::RESTORE_DEFAULT);
        let restore = icon_action(
            restore_id(action),
            restore_label,
            ROTATE_CCW,
            self.saving || !self.can_restore_default(action, cx),
            self.theme,
            cx.listener(move |this, _, _, cx| this.restore_default(action, cx)),
        );
        let controls = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_shrink_0()
            .child(recorder)
            .child(clear)
            .child(restore);
        div()
            .id(format!("keymap-row-{}", action.as_str()))
            .debug_selector({
                let selector = format!("keymap-row-{}", action.as_str());
                move || selector.clone()
            })
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(10.0))
            .bg(hsla(colors.card, self.theme.card_alpha()))
            .text_color(hsla(colors.card_foreground, 1.0))
            .when(!last, |this| {
                this.border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
            })
            .when(conflict.is_some(), |this| {
                this.bg(hsla(colors.destructive, 0.05))
            })
            .child(details)
            .child(controls)
    }

    fn recorder(
        &self,
        action: KeymapActionId,
        chords: &[String],
        label: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let recording = self.recording == Some(action);
        let record_for = self.text_argument(cx, keys::keymap::RECORD_FOR, "action", label);
        let selector = record_id(action);
        let (body_size, body_line) = typography.xs();
        let mut recorder = div()
            .id(record_id(action))
            .debug_selector(move || selector.clone())
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .min_h(px(32.0))
            .min_w(px(RECORDER_MIN_WIDTH))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if recording {
                    colors.primary
                } else {
                    colors.input
                },
                1.0,
            ))
            .bg(hsla(
                if recording {
                    colors.primary
                } else {
                    colors.background
                },
                if recording { 0.1 } else { 1.0 },
            ))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(record_for)
            .test_support();
        if recording {
            recorder = recorder.child(
                div()
                    .text_size(body_size)
                    .line_height(body_line)
                    .text_color(hsla(colors.primary, 1.0))
                    .child(self.text(cx, keys::keymap::RECORDING)),
            );
        } else if chords.is_empty() {
            recorder = recorder.child(
                div()
                    .text_size(body_size)
                    .line_height(body_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::keymap::UNBOUND)),
            );
        } else {
            for (index, chord) in chords.iter().enumerate() {
                let formatted = format_chord(chord, self.mac);
                let selector = format!("keymap-chord-{}-{index}", action.as_str());
                recorder = recorder.child(
                    div()
                        .id(format!("keymap-chord-{}-{index}", action.as_str()))
                        .debug_selector(move || selector.clone())
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .border(px(1.0))
                        .border_color(hsla(colors.border, 1.0))
                        .bg(hsla(colors.muted, 1.0))
                        .font_family("monospace")
                        .text_size(px(11.0))
                        .line_height(px(14.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .aria_label(formatted.clone())
                        .test_support()
                        .child(formatted),
                );
            }
        }
        if self.saving {
            return recorder;
        }
        recorder.on_click(
            cx.listener(move |this, _, window, cx| this.toggle_recording(action, window, cx)),
        )
    }

    fn help_line(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = if self.is_recording() {
            keys::keymap::RECORDING_HELP
        } else {
            keys::keymap::HELP
        };
        let (body_size, body_line) = typography.xs();
        div()
            .id(KEYMAP_HELP_ID)
            .debug_selector(|| KEYMAP_HELP_ID.to_string())
            .text_size(body_size)
            .line_height(body_line)
            .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
            .child(self.text(cx, key))
            .test_support()
    }
}

/// An icon-only action button that only registers its click while enabled.
fn icon_action(
    id: String,
    label: String,
    glyph: &'static [u8],
    disabled: bool,
    theme: Theme,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let selector = id.clone();
    let button = button(
        id,
        "",
        Variant::Ghost,
        ButtonSize::IconSm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(label)
    .flex_shrink_0()
    .action_icon_if(!disabled, glyph, hsla(theme.colors.foreground, 1.0), 14.0)
    .test_support();
    if disabled {
        return button;
    }
    button.on_click(on_click)
}

/// The one-line message under an action label: a conflict or a recording error.
fn alert_line(
    theme: Theme,
    typography: UiTypography,
    id: String,
    message: String,
) -> impl IntoElement + use<> {
    let selector = id.clone();
    let (body_size, body_line) = typography.xs();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::Alert)
        .aria_label(message.clone())
        .mt(px(2.0))
        .min_w(px(0.0))
        .whitespace_normal()
        .text_size(body_size)
        .line_height(body_line)
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(message)
        .test_support()
}

/// The advisory hint for a shortcut a remote shell already uses.
fn cli_hint_line(
    theme: Theme,
    typography: UiTypography,
    id: String,
    message: String,
) -> impl IntoElement + use<> {
    let color = if theme.uses_dark_variant() {
        AMBER_400
    } else {
        AMBER_600
    };
    let selector = id.clone();
    let (body_size, body_line) = typography.xs();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .role(Role::Alert)
        .aria_label(message.clone())
        .mt(px(2.0))
        .flex()
        .items_start()
        .gap(px(4.0))
        .min_w(px(0.0))
        .whitespace_normal()
        .text_size(body_size)
        .line_height(body_line)
        .text_color(hsla(color, 1.0))
        .child(div().flex_shrink_0().mt(px(1.0)).child(icon(
            TRIANGLE_ALERT,
            hsla(color, 1.0),
            12.0,
        )))
        .child(div().min_w(px(0.0)).child(message))
        .test_support()
}

/// The banner that shows a failed write above the header.
fn error_banner(theme: Theme, typography: UiTypography, message: &str) -> impl IntoElement + use<> {
    let colors = theme.colors;
    let (body_size, body_line) = typography.xs();
    div()
        .id(super::KEYMAP_ERROR_ID)
        .debug_selector(|| super::KEYMAP_ERROR_ID.to_string())
        .role(Role::Alert)
        .aria_label(message.to_string())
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
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(body_size)
                .line_height(body_line)
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
        .test_support()
}
