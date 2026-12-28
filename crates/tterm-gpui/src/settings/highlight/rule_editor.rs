//! The editor of the selected rule: its pattern and match type, the two match
//! options, and the text and background colors.
//!
//! The pattern is saved on Enter or blur, and only once it is valid; the error
//! shows while the user is still typing. The color fields save the same way, so
//! a half-typed hex value never reaches the file.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, ElementId, Role, Stateful, Toggled, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::highlight::error_key;
use tterm_core::keyword_highlight::{HIGHLIGHT_PALETTE_COLORS, HighlightRuleChanges};
use tterm_terminal::keyword_highlight::{HighlightRule, highlight_pattern_error};
use tterm_ui::components::icons::{CHECK, icon};
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::tokens::gpui::hsla;

use super::HighlightSetting;
use super::color_picker::HighlightColorField;

pub(crate) const HIGHLIGHT_PATTERN_INPUT_ID: &str = "highlight-pattern-input";
pub(crate) const HIGHLIGHT_PATTERN_ERROR_ID: &str = "highlight-pattern-error";
pub(crate) const HIGHLIGHT_KIND_KEYWORD_ID: &str = "highlight-kind-keyword";
pub(crate) const HIGHLIGHT_KIND_REGEX_ID: &str = "highlight-kind-regex";
pub(crate) const HIGHLIGHT_CASE_SENSITIVE_ID: &str = "highlight-case-sensitive";
pub(crate) const HIGHLIGHT_WHOLE_WORD_ID: &str = "highlight-whole-word";

impl HighlightSetting {
    /// Renders the editor for the rule the user selected.
    pub(super) fn rule_editor(
        &mut self,
        rule: &HighlightRule,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let pattern_label = self.text(cx, keys::highlight::PATTERN);
        let mut editor = div().flex().flex_col().gap(px(16.0)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(gpui_kit::FontWeight(500.0))
                        .child(pattern_label),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w(px(0.0)).when_some(
                            self.pattern_input.clone(),
                            |this, input| {
                                this.child(
                                    text_input(
                                        &input,
                                        InputOptions {
                                            theme: Some(self.theme),
                                            height: 32.0,
                                            ..InputOptions::default()
                                        },
                                    )
                                    .id(ElementId::Name(HIGHLIGHT_PATTERN_INPUT_ID.into()))
                                    .debug_selector(|| HIGHLIGHT_PATTERN_INPUT_ID.to_string())
                                    .font_family("monospace")
                                    .test_support(),
                                )
                            },
                        ))
                        .child(self.kind_chips(rule, cx)),
                ),
        );
        if let Some(error) = self.pattern_error(cx).and_then(error_key) {
            editor = editor.child(
                div()
                    .id(HIGHLIGHT_PATTERN_ERROR_ID)
                    .debug_selector(|| HIGHLIGHT_PATTERN_ERROR_ID.to_string())
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text(cx, error))
                    .test_support(),
            );
        }
        let case_label = self.text(cx, keys::highlight::CASE_SENSITIVE);
        let word_label = self.text(cx, keys::highlight::WHOLE_WORD);
        editor = editor.child(
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(24.0))
                .gap_y(px(8.0))
                .child(self.option_checkbox(
                    HIGHLIGHT_CASE_SENSITIVE_ID,
                    rule.case_sensitive,
                    case_label,
                    cx,
                    |this, checked, cx| this.set_rule_case_sensitive(checked, cx),
                ))
                .child(self.option_checkbox(
                    HIGHLIGHT_WHOLE_WORD_ID,
                    rule.whole_word,
                    word_label,
                    cx,
                    |this, checked, cx| this.set_rule_whole_word(checked, cx),
                )),
        );
        let mut colors_row = div().grid().grid_cols(2).gap(px(16.0));
        for field in [
            HighlightColorField::Foreground,
            HighlightColorField::Background,
        ] {
            colors_row = colors_row.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(gpui_kit::FontWeight(500.0))
                            .child(self.text(cx, field.label_key())),
                    )
                    .child(self.color_picker(field, rule, cx)),
            );
        }
        editor.child(colors_row)
    }

    /// The two match-type chips the rule can switch between.
    fn kind_chips(&self, rule: &HighlightRule, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut chips = div().flex().items_center().gap(px(6.0));
        for (id, kind, key) in [
            (
                HIGHLIGHT_KIND_KEYWORD_ID,
                "keyword",
                keys::highlight::KIND_KEYWORD,
            ),
            (
                HIGHLIGHT_KIND_REGEX_ID,
                "regex",
                keys::highlight::KIND_REGEX,
            ),
        ] {
            chips = chips.child(self.kind_chip(id, kind, key, rule, cx));
        }
        chips
    }

    /// One match-type chip.
    fn kind_chip(
        &self,
        id: &'static str,
        kind: &'static str,
        label_key: tterm_core::i18n::translate::TranslationKey,
        rule: &HighlightRule,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let colors = self.theme.colors;
        let active = rule.kind == kind;
        let label = self.text(cx, label_key);
        let rule_id = rule.id.clone();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .px(px(10.0))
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
            .aria_label(label.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !active {
                    this.set_rule_kind(&rule_id, kind, cx);
                }
            }))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(if active {
                        gpui_kit::FontWeight(500.0)
                    } else {
                        gpui_kit::FontWeight(400.0)
                    })
                    .text_color(hsla(
                        if active {
                            colors.primary
                        } else {
                            colors.foreground
                        },
                        1.0,
                    ))
                    .child(label),
            )
            .test_support()
    }

    /// A labelled checkbox for one match option.
    fn option_checkbox(
        &self,
        id: &'static str,
        checked: bool,
        label: String,
        cx: &mut Context<Self>,
        on_change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(ElementId::Name(format!("{id}-row").into()))
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .child(self.checkbox_box(id, checked, label.clone(), cx, on_change))
            .child(div().text_size(px(13.0)).line_height(px(18.0)).child(label))
    }

    /// The box of one match-option checkbox.
    fn checkbox_box(
        &self,
        id: &'static str,
        checked: bool,
        label: String,
        cx: &mut Context<Self>,
        on_change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let colors = self.theme.colors;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .size(px(14.0))
            .rounded(px(3.0))
            .border(px(1.0))
            .border_color(hsla(
                if checked {
                    colors.primary
                } else {
                    colors.input
                },
                1.0,
            ))
            .when(checked, |this| {
                this.bg(hsla(colors.primary, 1.0))
                    .child(div().flex_none().child(icon(
                        CHECK,
                        hsla(colors.primary_foreground, 1.0),
                        10.0,
                    )))
            })
            .cursor_pointer()
            .role(Role::CheckBox)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_label(label)
            .on_click(cx.listener(move |this, _, _, cx| on_change(this, !checked, cx)))
            .test_support()
    }
}

impl HighlightSetting {
    /// Saves the pattern field on blur or Enter, only when it is valid and changed.
    pub(super) fn commit_pattern(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let (Some(input), Some(rule)) = (self.pattern_input.clone(), self.selected_rule(cx)) else {
            return;
        };
        let pattern = input.read(cx).value().to_string();
        if pattern == rule.pattern {
            return;
        }
        let candidate = HighlightRule {
            pattern: pattern.clone(),
            ..rule
        };
        if highlight_pattern_error(&candidate).is_some() {
            cx.notify();
            return;
        }
        self.update_selected_rule(
            HighlightRuleChanges {
                pattern: Some(pattern),
                ..Default::default()
            },
            cx,
        );
    }

    /// The pattern problem to show below the field: `None` for a usable pattern
    /// and for the empty one, the way the reference page hides it.
    pub(super) fn pattern_error(&self, cx: &App) -> Option<&'static str> {
        let rule = self.selected_rule(cx)?;
        let pattern = self
            .pattern_input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_else(|| rule.pattern.clone());
        match highlight_pattern_error(&HighlightRule { pattern, ..rule }) {
            Some("empty") | None => None,
            Some(code) => Some(code),
        }
    }

    /// Saves a custom `#rrggbb` field on blur or Enter.
    pub(super) fn commit_custom_color(
        &mut self,
        field: HighlightColorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rule) = self.selected_rule(cx) else {
            return;
        };
        let Some(input) = self.custom_input(field).cloned() else {
            return;
        };
        let text = input.read(cx).value().trim().to_string();
        let color = if text.is_empty() {
            Some(None)
        } else {
            parse_custom_hex(&text).map(Some)
        };
        match color {
            Some(color) => {
                if field.color(&rule) == &color {
                    return;
                }
                self.update_selected_rule(field.changes(color), cx);
            }
            None => {
                // An unreadable value is not saved; the field returns to the
                // color the rule still holds.
                let saved = field.custom_text(&rule);
                input.update(cx, |state, cx| state.set_value(saved, window, cx));
                cx.notify();
            }
        }
    }

    /// Saves one color a palette swatch or the None control picked.
    pub(super) fn pick_rule_color(
        &mut self,
        field: HighlightColorField,
        color: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.custom_picker = None;
        let Some(rule) = self.selected_rule(cx) else {
            return;
        };
        if field.color(&rule) == &color {
            return;
        }
        self.update_selected_rule(field.changes(color.clone()), cx);
        let text = color
            .as_deref()
            .filter(|value| !HIGHLIGHT_PALETTE_COLORS.contains(value))
            .unwrap_or_default()
            .to_string();
        if let Some(input) = self.custom_input(field).cloned() {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }
}

/// Parses a custom color field: exactly `#rrggbb`, stored lowercase.
fn parse_custom_hex(text: &str) -> Option<String> {
    let value = text.trim();
    if value.len() == 7
        && value.starts_with('#')
        && value[1..]
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        Some(value.to_ascii_lowercase())
    } else {
        None
    }
}
