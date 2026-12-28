//! The swatch row a rule's text color or background uses: None, the sixteen
//! terminal palette colors the current theme resolves, or a custom hex value.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, Hsla, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::highlight::palette_color_key;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keyword_highlight::{HIGHLIGHT_PALETTE_COLORS, HighlightRuleChanges};
use tterm_terminal::keyword_highlight::{HighlightPalette, HighlightRule, resolve_highlight_color};
use tterm_terminal_view::view::highlight::palette_to_highlight_palette;
use tterm_ui::components::icons::{BAN, PALETTE, icon};
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::tokens::gpui::hsla;

use super::HighlightSetting;
use super::custom_picker::custom_toggle_id;

pub(crate) const HIGHLIGHT_FG_NONE_ID: &str = "highlight-fg-none";
pub(crate) const HIGHLIGHT_BG_NONE_ID: &str = "highlight-bg-none";
pub(crate) const HIGHLIGHT_FG_CUSTOM_INPUT_ID: &str = "highlight-fg-custom-input";
pub(crate) const HIGHLIGHT_BG_CUSTOM_INPUT_ID: &str = "highlight-bg-custom-input";

const SWATCH_SIZE: f32 = 24.0;
const DOT_SIZE: f32 = 16.0;
const CUSTOM_FIELD_WIDTH: f32 = 96.0;

/// One swatch a color picker draws.
pub(super) struct SwatchSpec {
    /// The debug selector the route tests find the swatch by.
    pub(super) id: String,
    /// The fill color, or `None` for the None control.
    pub(super) fill: Option<Hsla>,
    /// Whether this swatch is the rule'scurrent choice.
    pub(super) selected: bool,
    /// The accessible label.
    pub(super) label: String,
    /// The dot or icon the swatch draws.
    pub(super) child: gpui_kit::AnyElement,
}

/// The debug selector of the swatch that shows one palette color.
pub(crate) fn swatch_id(field: HighlightColorField, name: &str) -> String {
    format!("highlight-{}-color-{name}", field_prefix(field))
}

/// The debug selector of the None control.
fn none_id(field: HighlightColorField) -> &'static str {
    match field {
        HighlightColorField::Foreground => HIGHLIGHT_FG_NONE_ID,
        HighlightColorField::Background => HIGHLIGHT_BG_NONE_ID,
    }
}

/// The debug selector of one color's swatch group.
fn picker_id(field: HighlightColorField) -> String {
    format!("highlight-{}-picker", field_prefix(field))
}

/// The debug selector of the custom field's frame.
fn custom_control_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom-control", field_prefix(field))
}

/// The selector prefix of one field.
pub(super) fn field_prefix(field: HighlightColorField) -> &'static str {
    match field {
        HighlightColorField::Foreground => "fg",
        HighlightColorField::Background => "bg",
    }
}

/// The debug selector of the custom hex field.
fn custom_input_id(field: HighlightColorField) -> &'static str {
    match field {
        HighlightColorField::Foreground => HIGHLIGHT_FG_CUSTOM_INPUT_ID,
        HighlightColorField::Background => HIGHLIGHT_BG_CUSTOM_INPUT_ID,
    }
}

impl HighlightSetting {
    /// Renders one color's None control, palette swatches and custom field.
    pub(super) fn color_picker(
        &mut self,
        field: HighlightColorField,
        rule: &HighlightRule,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let palette: HighlightPalette = palette_to_highlight_palette(&self.terminal_palette);
        let selected = field.color(rule).clone();
        let label = self.text(cx, field.label_key());
        let none_label = self.text(cx, keys::highlight::COLOR_NONE);
        let mut row = div()
            .id(ElementId::Name(picker_id(field).into()))
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(6.0))
            .role(Role::RadioGroup)
            .aria_label(label)
            .child(self.swatch(
                SwatchSpec {
                    id: none_id(field).to_string(),
                    fill: None,
                    selected: selected.is_none(),
                    label: none_label,
                    child: icon(BAN, hsla(colors.muted_foreground, 1.0), 12.0).into_any_element(),
                },
                cx,
                move |this, window, cx| this.pick_rule_color(field, None, window, cx),
            ));
        for name in HIGHLIGHT_PALETTE_COLORS {
            let Some(color) =
                resolve_highlight_color(Some(name), &palette).and_then(|hex| hex_color(&hex))
            else {
                continue;
            };
            let name_label = palette_color_key(name)
                .map(|key| self.text(cx, key))
                .unwrap_or_else(|| name.to_string());
            let dot = div()
                .size(px(DOT_SIZE))
                .rounded(px(2.0))
                .bg(color)
                .into_any_element();
            row = row.child(self.swatch(
                SwatchSpec {
                    id: swatch_id(field, name),
                    fill: Some(color),
                    selected: selected.as_deref() == Some(name),
                    label: name_label,
                    child: dot,
                },
                cx,
                move |this, window, cx| {
                    this.pick_rule_color(field, Some(name.to_string()), window, cx);
                },
            ));
        }
        let row = row.child(self.custom_control(field, rule, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(row)
            .children(self.custom_picker_panel(field, cx))
    }

    /// One swatch: the selected border, the handled click and an optional fill.
    fn swatch(
        &self,
        spec: SwatchSpec,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let SwatchSpec {
            id,
            fill,
            selected,
            label,
            child,
        } = spec;
        let colors = self.theme.colors;
        let selector = id.clone();
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(SWATCH_SIZE))
            .rounded(px(6.0))
            .border(px(2.0))
            .border_color(hsla(
                if selected {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .when_some(fill, |this, color| this.bg(color))
            .cursor_pointer()
            .role(Role::RadioButton)
            .aria_selected(selected)
            .aria_label(label)
            .child(child)
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            .test_support()
    }

    /// The custom hex field, with a dot showing the value it holds.
    fn custom_control(
        &self,
        field: HighlightColorField,
        rule: &HighlightRule,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let custom = field.color(rule).as_deref().and_then(hex_color);
        let label = self.text(cx, keys::highlight::COLOR_CUSTOM);
        let mut control = div()
            .id(ElementId::Name(custom_control_id(field).into()))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0))
            .h(px(SWATCH_SIZE + 8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if custom.is_some() {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .px(px(4.0));
        control = control.child(self.custom_toggle(field, custom, label.clone(), cx));
        if let Some(input) = self.custom_input(field) {
            control = control.child(
                text_input(
                    input,
                    InputOptions {
                        theme: Some(self.theme),
                        height: 26.0,
                        ..InputOptions::default()
                    },
                )
                .id(ElementId::Name(custom_input_id(field).into()))
                .debug_selector(move || custom_input_id(field).to_string())
                .w(px(CUSTOM_FIELD_WIDTH))
                .test_support(),
            );
        }
        control.aria_label(label)
    }
}

impl HighlightSetting {
    /// The button that opens the custom color's picker: the custom color
    /// once there is one, a palette mark before that.
    fn custom_toggle(
        &self,
        field: HighlightColorField,
        custom: Option<Hsla>,
        label: String,
        cx: &mut Context<Self>,
    ) -> gpui_kit::base::ObservedElement<Stateful<Div>> {
        let colors = self.theme.colors;
        let open = self.custom_picker_open(field);
        let id = custom_toggle_id(field);
        let selector = id.clone();
        let content = match custom {
            Some(color) => div()
                .size(px(DOT_SIZE))
                .rounded(px(2.0))
                .bg(color)
                .into_any_element(),
            None => icon(PALETTE, hsla(colors.muted_foreground, 1.0), 14.0).into_any_element(),
        };
        div()
            .id(ElementId::Name(id.into()))
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(SWATCH_SIZE))
            .rounded(px(4.0))
            .when(open, |this| this.bg(hsla(colors.muted, 1.0)))
            .hover(|style| style.bg(hsla(colors.muted, 1.0)))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .child(content)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle_custom_picker(field, window, cx);
            }))
            .test_support()
    }
}

/// One highlight color a rule can set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HighlightColorField {
    Foreground,
    Background,
}

/// Converts the terminal palette color a rule resolved to a drawing color.
pub(super) fn hex_color(value: &str) -> Option<gpui_kit::Hsla> {
    gpui_kit::Rgba::try_from(value)
        .ok()
        .map(gpui_kit::Hsla::from)
}

/// Converts a terminal palette entry to a drawing color.
pub(super) fn palette_color(value: tterm_terminal::palette::Rgba) -> gpui_kit::Hsla {
    gpui_kit::Hsla::from(gpui_kit::Rgba {
        r: f32::from(value.r) / 255.0,
        g: f32::from(value.g) / 255.0,
        b: f32::from(value.b) / 255.0,
        a: f32::from(value.a) / 255.0,
    })
}

impl HighlightColorField {
    /// The catalogue label of the color's column.
    pub(super) fn label_key(self) -> TranslationKey {
        match self {
            Self::Foreground => keys::highlight::FOREGROUND,
            Self::Background => keys::highlight::BACKGROUND,
        }
    }

    /// The color the rule stores for this field.
    pub(super) fn color(self, rule: &HighlightRule) -> &Option<String> {
        match self {
            Self::Foreground => &rule.foreground,
            Self::Background => &rule.background,
        }
    }

    /// The edit that replaces this field's color.
    pub(super) fn changes(self, color: Option<String>) -> HighlightRuleChanges {
        match self {
            Self::Foreground => HighlightRuleChanges {
                foreground: Some(color),
                ..Default::default()
            },
            Self::Background => HighlightRuleChanges {
                background: Some(color),
                ..Default::default()
            },
        }
    }

    /// The value the custom hex field shows: empty unless the color is a hex
    /// value rather than a palette name.
    pub(super) fn custom_text(self, rule: &HighlightRule) -> String {
        match self.color(rule) {
            Some(value) if !HIGHLIGHT_PALETTE_COLORS.contains(&value.as_str()) => value.clone(),
            _ => String::new(),
        }
    }
}
