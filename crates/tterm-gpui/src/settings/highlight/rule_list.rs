//! The list of rules in the editing set, each with its enabled box, its
//! pattern in the colors the rule resolves, and the row actions.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, Role, Stateful, Toggled, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::keyword_highlight::{
    HighlightRuleChanges, MAX_HIGHLIGHT_RULES, add_highlight_rule, move_highlight_rule,
    new_highlight_rule, remove_highlight_rule, update_highlight_rule,
};
use tterm_terminal::keyword_highlight::{
    HighlightPalette, HighlightRule, highlight_pattern_error, resolve_highlight_color,
};
use tterm_terminal_view::view::highlight::palette_to_highlight_palette;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{ARROW_DOWN, ARROW_UP, CHECK, TRASH_2, icon};
use tterm_ui::tokens::gpui::hsla;

use super::HighlightSetting;
use super::color_picker::{hex_color, palette_color};

pub(crate) const HIGHLIGHT_RULES_ID: &str = "highlight-rules";
pub(crate) const HIGHLIGHT_NO_RULES_ID: &str = "highlight-no-rules";

/// The debug selector of one rule's row.
pub(crate) fn rule_row_id(rule_id: &str) -> String {
    format!("highlight-rule-row-{rule_id}")
}

/// The debug selector of one rule's enabled box.
pub(crate) fn rule_toggle_id(rule_id: &str) -> String {
    format!("highlight-rule-toggle-{rule_id}")
}

/// The debug selector of the control that selects one rule for the editor.
pub(crate) fn rule_select_id(rule_id: &str) -> String {
    format!("highlight-rule-select-{rule_id}")
}

/// The debug selector of one rule's move-up button.
pub(crate) fn rule_move_up_id(rule_id: &str) -> String {
    format!("highlight-rule-up-{rule_id}")
}

/// The debug selector of one rule's move-down button.
pub(crate) fn rule_move_down_id(rule_id: &str) -> String {
    format!("highlight-rule-down-{rule_id}")
}

/// The debug selector of one rule's delete button.
pub(crate) fn rule_delete_id(rule_id: &str) -> String {
    format!("highlight-rule-delete-{rule_id}")
}

impl HighlightSetting {
    /// Renders the editing set's rules in order, or the empty state.
    pub(super) fn rule_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let rules = self.editing_set(cx).rules;
        if rules.is_empty() {
            let (font_size, line_height) = (px(12.0), px(16.0));
            return div()
                .id(HIGHLIGHT_NO_RULES_ID)
                .debug_selector(|| HIGHLIGHT_NO_RULES_ID.to_string())
                .rounded(px(6.0))
                .border(px(1.0))
                .border_dashed()
                .border_color(hsla(colors.border, 1.0))
                .px(px(12.0))
                .py(px(16.0))
                .text_size(font_size)
                .line_height(line_height)
                .text_color(hsla(colors.muted_foreground, 1.0))
                .text_center()
                .child(self.text(cx, keys::highlight::NO_RULES))
                .test_support()
                .into_any_element();
        }
        let palette = palette_to_highlight_palette(&self.terminal_palette);
        let last = rules.len().saturating_sub(1);
        let mut list = div()
            .id(HIGHLIGHT_RULES_ID)
            .debug_selector(|| HIGHLIGHT_RULES_ID.to_string())
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .role(Role::List)
            .aria_label(self.text(cx, keys::highlight::RULES));
        for (index, rule) in rules.iter().enumerate() {
            list = list.child(self.rule_row(rule, index, last, &palette, cx));
        }
        list.test_support().into_any_element()
    }

    /// One rule row: its enabled box, the pattern in its colors, the match
    /// type, the inactive warning and the row actions.
    fn rule_row(
        &self,
        rule: &HighlightRule,
        index: usize,
        last: usize,
        palette: &HighlightPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let selected = self.selected_rule_id.as_deref() == Some(rule.id.as_str());
        let inactive = highlight_pattern_error(rule).is_some();
        let foreground = resolve_highlight_color(rule.foreground.as_deref(), palette)
            .and_then(|hex| hex_color(&hex))
            .unwrap_or_else(|| palette_color(self.terminal_palette.foreground));
        let background = resolve_highlight_color(rule.background.as_deref(), palette)
            .and_then(|hex| hex_color(&hex))
            .unwrap_or_else(|| palette_color(self.terminal_palette.background));
        let pattern = if rule.pattern.is_empty() {
            self.text(cx, keys::highlight::EMPTY_PATTERN)
        } else {
            rule.pattern.clone()
        };
        let kind = self.text(
            cx,
            if rule.kind == "regex" {
                keys::highlight::KIND_REGEX
            } else {
                keys::highlight::KIND_KEYWORD
            },
        );
        let select_id = rule_select_id(&rule.id);
        let toggle_id = rule_toggle_id(&rule.id);
        let toggle_label = self.text(cx, keys::highlight::RULE_ENABLED);
        let mut row = div()
            .id(rule_row_id(&rule.id))
            .debug_selector({
                let id = rule_row_id(&rule.id);
                move || id.clone()
            })
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(6.0))
            .when(index != last, |this| {
                this.border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
            })
            .when(selected, |this| this.bg(hsla(colors.primary, 0.15)));
        row = row.child(self.rule_checkbox(&toggle_id, rule.enabled, toggle_label, rule, cx));
        row = row.child(
            div()
                .id(ElementId::Name(select_id.clone().into()))
                .debug_selector(move || select_id.clone())
                .flex()
                .flex_1()
                .min_w(px(0.0))
                .items_center()
                .gap(px(8.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_selected(selected)
                .on_click(cx.listener({
                    let rule_id = rule.id.clone();
                    move |this, _, _, cx| this.select_rule(rule_id.clone(), cx)
                }))
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .rounded(px(4.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .font_family("monospace")
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(foreground)
                        .bg(background)
                        .when(!rule.enabled, |this| this.opacity(0.5))
                        .child(pattern),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.0))
                        .line_height(px(14.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(kind),
                )
                .when(inactive, |this| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .line_height(px(14.0))
                            .text_color(hsla(colors.destructive, 1.0))
                            .child(self.text(cx, keys::highlight::RULE_INACTIVE)),
                    )
                })
                .test_support(),
        );
        row = row.child(self.rule_icon_button(
            rule_move_up_id(&rule.id),
            ARROW_UP,
            self.text(cx, keys::highlight::MOVE_UP),
            index == 0,
            cx,
            {
                let rule_id = rule.id.clone();
                move |this, _, cx| {
                    this.move_rule(&rule_id, -1, cx);
                }
            },
        ));
        row = row.child(self.rule_icon_button(
            rule_move_down_id(&rule.id),
            ARROW_DOWN,
            self.text(cx, keys::highlight::MOVE_DOWN),
            index == last,
            cx,
            {
                let rule_id = rule.id.clone();
                move |this, _, cx| {
                    this.move_rule(&rule_id, 1, cx);
                }
            },
        ));
        row.child(self.rule_icon_button(
            rule_delete_id(&rule.id),
            TRASH_2,
            self.text(cx, keys::highlight::DELETE_RULE),
            false,
            cx,
            {
                let rule_id = rule.id.clone();
                move |this, _, cx| this.remove_rule(&rule_id, cx)
            },
        ))
        .test_support()
    }

    /// The enabled box of one rule.
    fn rule_checkbox(
        &self,
        id: &str,
        checked: bool,
        label: String,
        rule: &HighlightRule,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let colors = self.theme.colors;
        let selector = id.to_string();
        let rule_id = rule.id.clone();
        div()
            .id(ElementId::Name(id.to_string().into()))
            .debug_selector(move || selector.clone())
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_rule_enabled(&rule_id, !checked, cx);
            }))
            .test_support()
    }

    /// One row action, drawn as an icon button.
    fn rule_icon_button(
        &self,
        id: String,
        glyph: &'static [u8],
        label: String,
        disabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let colors = self.theme.colors;
        let selector = id.clone();
        button(
            ElementId::Name(id.into()),
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .child(
            div()
                .flex_none()
                .child(icon(glyph, hsla(colors.foreground, 1.0), 12.0)),
        )
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .test_support()
    }
}

impl HighlightSetting {
    /// Appends the default new rule to the editing set and selects it.
    pub(super) fn add_rule(&mut self, cx: &mut Context<Self>) {
        let set = self.editing_set(cx);
        if set.rules.len() >= MAX_HIGHLIGHT_RULES {
            return;
        }
        let rule = new_highlight_rule();
        let rule_id = rule.id.clone();
        let set_id = set.id;
        self.edit_set(&set_id, |set| add_highlight_rule(set, rule.clone()), cx);
        self.selected_rule_id = Some(rule_id);
        self.pattern_synced = None;
        self.selection_synced = None;
        cx.notify();
    }

    /// Shows one rule in the editor.
    fn select_rule(&mut self, rule_id: String, cx: &mut Context<Self>) {
        if self.selected_rule_id.as_ref() == Some(&rule_id) {
            return;
        }
        self.selected_rule_id = Some(rule_id);
        cx.notify();
    }

    /// Saves whether one rule is enabled.
    pub(super) fn toggle_rule_enabled(
        &mut self,
        rule_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let changes = HighlightRuleChanges {
            enabled: Some(enabled),
            ..Default::default()
        };
        let set_id = self.editing_set(cx).id;
        self.edit_set(
            &set_id,
            |set| update_highlight_rule(set, rule_id, changes.clone()),
            cx,
        );
    }

    /// Moves one rule by `offset` positions in the editing set.
    pub(super) fn move_rule(&mut self, rule_id: &str, offset: isize, cx: &mut Context<Self>) {
        let set_id = self.editing_set(cx).id;
        self.edit_set(&set_id, |set| move_highlight_rule(set, rule_id, offset), cx);
    }

    /// Removes one rule and clears the selection when it named the rule.
    pub(super) fn remove_rule(&mut self, rule_id: &str, cx: &mut Context<Self>) {
        let set_id = self.editing_set(cx).id;
        self.edit_set(&set_id, |set| remove_highlight_rule(set, rule_id), cx);
        if self.selected_rule_id.as_deref() == Some(rule_id) {
            self.selected_rule_id = None;
            self.pattern_synced = None;
            self.selection_synced = None;
        }
    }

    /// Saves one rule's match type.
    pub(super) fn set_rule_kind(&mut self, rule_id: &str, kind: &str, cx: &mut Context<Self>) {
        let changes = HighlightRuleChanges {
            kind: Some(kind.to_string()),
            ..Default::default()
        };
        let set_id = self.editing_set(cx).id;
        self.edit_set(
            &set_id,
            |set| update_highlight_rule(set, rule_id, changes.clone()),
            cx,
        );
    }

    /// Saves whether the selected rule matches case.
    pub(super) fn set_rule_case_sensitive(&mut self, case_sensitive: bool, cx: &mut Context<Self>) {
        self.update_selected_rule(
            HighlightRuleChanges {
                case_sensitive: Some(case_sensitive),
                ..Default::default()
            },
            cx,
        );
    }

    /// Saves whether the selected rule matches whole words only.
    pub(super) fn set_rule_whole_word(&mut self, whole_word: bool, cx: &mut Context<Self>) {
        self.update_selected_rule(
            HighlightRuleChanges {
                whole_word: Some(whole_word),
                ..Default::default()
            },
            cx,
        );
    }
}
