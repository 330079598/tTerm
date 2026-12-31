//! The collapsible sudo prompt pattern editor on the sudo autofill card.
//!
//! Extra prompts are few and rarely needed, so the field starts folded away
//! behind a summary of what tTerm already recognizes. The draft is saved when
//! the field loses focus, and only once every non-empty line compiles as a
//! regular expression: the terminal never meets a pattern it cannot match, and a
//! refused save keeps the text so the user can fix the line the error names.

use gpui_kit::Focusable as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, Role, Stateful, TestSupportExt as _, Window, div, px};
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_terminal::sudo_prompt::is_valid_prompt_pattern;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{CHEVRON_DOWN, CHEVRON_UP, KEY_ROUND, TRIANGLE_ALERT, icon};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::view::{SwitchRow, Toggle};
use super::{
    ConnectionSection, ConnectionSetting, ConnectionValues, PASSWORD_FEEDBACK_ROW_ID,
    PASSWORD_FEEDBACK_SWITCH_ID, SUDO_SECTION_ID,
};

/// The debug selectors of the folded row, its button and the field it reveals.
pub(crate) const ROW_ID: &str = "settings-connection-sudo-patterns-row";
pub(crate) const TOGGLE_ID: &str = "settings-connection-sudo-patterns-toggle";
pub(crate) const FIELD_ID: &str = "settings-connection-sudo-patterns-field";
pub(crate) const INVALID_ID: &str = "settings-connection-sudo-patterns-invalid";

/// The height of the pattern field, in logical pixels.
const FIELD_HEIGHT: f32 = 96.0;
/// The width the open row's controls keep together, like the reference page's
/// `max-w-md`.
const ROW_CONTROL_WIDTH: f32 = 448.0;

/// The patterns a draft holds: one per line, trimmed, with blanks dropped.
pub(crate) fn parse(draft: &str) -> Vec<String> {
    draft
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The first pattern in a draft that is not a valid regular expression.
pub(crate) fn first_invalid(draft: &str) -> Option<String> {
    parse(draft)
        .into_iter()
        .find(|pattern| !is_valid_prompt_pattern(pattern))
}

/// Follows the saved patterns into the field after a save or an external edit.
///
/// The field is written only when the stored patterns changed since it last
/// showed them, so a refused save keeps the draft the user still has to fix.
pub(super) fn sync_field(
    setting: &mut ConnectionSetting,
    values: &ConnectionValues,
    window: &mut Window,
    cx: &mut Context<ConnectionSetting>,
) {
    if setting.patterns_synced == values.sudo_prompt_patterns {
        return;
    }
    setting.patterns_synced = values.sudo_prompt_patterns.clone();
    let text = values.sudo_prompt_patterns.join("\n");
    if let Some(input) = &setting.patterns_input {
        input.update(cx, |state, cx| state.set_value(text, window, cx));
    }
}

impl ConnectionSetting {
    /// The sudo autofill card: the password feedback switch and, below it, the
    /// folded prompt pattern row.
    pub(super) fn sudo_section(
        &mut self,
        values: &ConnectionValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::Sudo);
        let feedback = self.switch_row(
            SwitchRow {
                row_id: PASSWORD_FEEDBACK_ROW_ID,
                switch_id: PASSWORD_FEEDBACK_SWITCH_ID,
                title: self.text(cx, keys::CONNECTION_PASSWORD_FEEDBACK),
                description: self.text(cx, keys::CONNECTION_PASSWORD_FEEDBACK_DESC),
                checked: values.password_feedback,
                disabled: self.saving,
                toggle: Toggle::PasswordFeedback,
                focus: &focus,
            },
            typography,
            cx,
        );
        let rows = vec![
            feedback.into_any_element(),
            self.patterns_row(values, typography, window, cx)
                .into_any_element(),
        ];
        settings_section(
            SettingsSectionSpec {
                id: SUDO_SECTION_ID,
                icon: Some(KEY_ROUND),
                title: self.text(cx, keys::CONNECTION_SUDO_AUTOFILL),
                description: Some(self.text(cx, keys::CONNECTION_SUDO_AUTOFILL_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .track_focus(&focus)
    }

    /// Opens or folds the pattern field, and loads its text when it opens.
    pub(super) fn toggle_patterns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.patterns_expanded = !self.patterns_expanded;
        if self.patterns_expanded {
            self.ensure_patterns_input(window, cx);
            if let Some(input) = &self.patterns_input {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// Creates the pattern field on first use and subscribes to its events.
    pub(super) fn ensure_patterns_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.patterns_input.is_some() {
            return;
        }
        let saved = self.values(cx).sudo_prompt_patterns;
        let input = cx.new(|cx| TextareaState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(saved.join("\n"), window, cx)
        });
        self.patterns_synced = saved;
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _window, cx| {
            if matches!(event, InputEvent::Blur) {
                this.commit_patterns(cx);
            } else if matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                // Keep the inline error in step with the draft.
                cx.notify();
            }
        });
        self.input_events.push(subscription);
        self.patterns_input = Some(input);
    }

    /// Saves the draft when every line compiles and something changed.
    fn commit_patterns(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(input) = self.patterns_input.clone() else {
            return;
        };
        let draft = input.read(cx).value().to_string();
        if first_invalid(&draft).is_some() {
            // The inline error already names the line; a refused save keeps
            // the draft so the user can fix it.
            cx.notify();
            return;
        }
        let next = parse(&draft);
        if next == self.values(cx).sudo_prompt_patterns {
            return;
        }
        // The synced copy follows the stored patterns, not the draft, so a
        // refused save leaves the text the user still has to fix.
        self.save_edit(
            ConnectionSettingsEdit {
                sudo_prompt_patterns: Some(next),
                ..ConnectionSettingsEdit::default()
            },
            cx,
        );
    }

    /// The folded row: the summary, the show/hide button and, once open, the
    /// description, the field and the invalid-pattern message.
    fn patterns_row(
        &mut self,
        values: &ConnectionValues,
        typography: UiTypography,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let expanded = self.patterns_expanded;
        if expanded {
            self.ensure_patterns_input(window, cx);
        }
        let summary = self.patterns_summary(values, cx);
        let title = self.text(cx, keys::CONNECTION_SUDO_PATTERNS);
        let action = self.patterns_toggle(expanded, cx);
        let body = if expanded {
            Some(
                self.patterns_body(typography, window, cx)
                    .into_any_element(),
            )
        } else {
            None
        };
        let focus = self.focus_for(ConnectionSection::Sudo);
        settings_row(SettingsRowSpec {
            id: ROW_ID,
            title,
            description: Some(summary),
            icon: None,
            action: Some(action.into_any_element()),
            body,
            theme: self.theme,
            typography,
        })
        .track_focus(&focus)
    }

    /// The summary line: what tTerm recognizes, and how many custom patterns
    /// are stored when there are any.
    fn patterns_summary(&self, values: &ConnectionValues, cx: &mut Context<Self>) -> String {
        let count = values.sudo_prompt_patterns.len();
        if count == 0 {
            return self.text(cx, keys::CONNECTION_SUDO_PATTERNS_SUMMARY);
        }
        self.text_count(
            cx,
            keys::connection::SUDO_PROMPT_PATTERNS_SUMMARY_COUNT,
            count,
        )
    }

    /// The Show/Hide button the row carries as its action.
    fn patterns_toggle(&self, expanded: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (key, glyph) = if expanded {
            (keys::connection::SUDO_PROMPT_PATTERNS_HIDE, CHEVRON_UP)
        } else {
            (keys::connection::SUDO_PROMPT_PATTERNS_SHOW, CHEVRON_DOWN)
        };
        let label = self.text(cx, key);
        button(
            TOGGLE_ID,
            label.clone(),
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| TOGGLE_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, window, cx| this.toggle_patterns(window, cx)))
        .action_icon(glyph, hsla(self.theme.colors.foreground, 1.0), 14.0)
        .test_support()
    }

    /// The open row's description, monospace field and inline error.
    fn patterns_body(
        &mut self,
        typography: UiTypography,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let Some(input) = self.patterns_input.clone() else {
            return div();
        };
        let invalid = first_invalid(input.read(cx).value().as_ref());
        let (body_size, _) = typography.xs();
        let border = if invalid.is_some() {
            colors.destructive
        } else {
            colors.input
        };
        let description = self.text(cx, keys::CONNECTION_SUDO_PATTERNS_DESC);
        let message = invalid.map(|pattern| {
            self.text_argument(
                cx,
                keys::connection::SUDO_PROMPT_PATTERNS_INVALID,
                "pattern",
                ArgumentValue::Text(&pattern),
            )
        });
        let field = self.patterns_field(&input, border, typography, window, cx);
        let mut body = div()
            .w(px(ROW_CONTROL_WIDTH))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .whitespace_normal()
                    .text_size(body_size)
                    .line_height(typography.px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(field);
        if let Some(message) = message {
            body = body.child(invalid_message(self.theme, typography, message));
        }
        body
    }

    /// The monospace multi-line field over the shared textarea state.
    fn patterns_field(
        &self,
        input: &Entity<TextareaState>,
        border: Hsl,
        typography: UiTypography,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::CONNECTION_SUDO_PATTERNS_FIELD);
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id(FIELD_ID)
            .debug_selector(|| FIELD_ID.to_string())
            .h(px(FIELD_HEIGHT))
            .w_full()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(if focused { colors.ring } else { border }, 1.0))
            .bg(hsla(
                colors.input,
                if self.theme.uses_dark_variant() {
                    0.3
                } else {
                    0.0
                },
            ))
            .child(
                Textarea::new(input)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .p(px(8.0))
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(typography.px(18.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .aria_label(label),
            )
            .test_support()
    }
}

/// The inline message that names the first pattern that will not compile.
fn invalid_message(theme: Theme, typography: UiTypography, message: String) -> Stateful<Div> {
    let colors = theme.colors;
    let (_, line) = typography.xs();
    div()
        .id(INVALID_ID)
        .debug_selector(|| INVALID_ID.to_string())
        .flex()
        .items_start()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 12.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .line_height(line)
                .text_color(hsla(colors.destructive, 1.0))
                .child(message),
        )
}
