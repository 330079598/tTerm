//! Rendering for the Tab Appearance section: the width mode, the standard
//! width field and the tab icon switch.
//!
//! The width group opens with a divider because the Appearance page places it
//! directly below the theme editor; the icon group divides itself from the
//! width group the same way.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{CHECK, GALLERY_HORIZONTAL, SHAPES, TRIANGLE_ALERT, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::*;

/// The width mode choices in the order the reference page shows them.
const WIDTH_MODE_CHOICES: [(&str, &str, TranslationKey); 2] = [
    (
        "adaptive",
        WIDTH_ADAPTIVE_ID,
        keys::tab_appearance::TAB_WIDTH_ADAPTIVE,
    ),
    (
        STANDARD_WIDTH_MODE,
        WIDTH_STANDARD_ID,
        keys::tab_appearance::TAB_WIDTH_STANDARD,
    ),
];

/// The field width in logical pixels, wide enough for three digits and their
/// spinner in the reference layout.
const WIDTH_INPUT: f32 = 96.0;

/// One button of the width-mode choice row.
struct WidthModeOption {
    id: &'static str,
    label: String,
    active: bool,
    mode: &'static str,
}

impl TabAppearanceSetting {
    /// Renders every Tab preference as one stack of two groups.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, &error));
        }
        section
            .child(self.width_section(&values, cx))
            .child(self.icons_section(&values, cx))
    }

    fn width_section(
        &self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let mut section = div()
            .id(WIDTH_SECTION_ID)
            .debug_selector(|| WIDTH_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(16.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(24.0))
            .child(self.header(
                GALLERY_HORIZONTAL,
                keys::tab_appearance::TAB_WIDTH,
                Some(keys::tab_appearance::TAB_WIDTH_DESC),
                cx,
            ))
            .child(self.width_mode_row(values, cx));
        if values.width_mode == STANDARD_WIDTH_MODE {
            section = section.child(self.standard_width_row(cx));
        }
        section.test_support()
    }

    fn width_mode_row(&self, values: &TabAppearanceValues, cx: &mut Context<Self>) -> Div {
        let options = WIDTH_MODE_CHOICES
            .into_iter()
            .map(|(mode, id, key)| WidthModeOption {
                id,
                label: self.text(cx, key),
                active: values.width_mode == mode,
                mode,
            })
            .collect::<Vec<_>>();
        let mut segments = div()
            .flex()
            .gap(px(8.0))
            .mt(px(8.0))
            .track_focus(&self.width_mode_focus);
        for option in options {
            segments = segments.child(self.segment(option, cx));
        }
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(self.field_label(self.text(cx, keys::tab_appearance::TAB_WIDTH_MODE)))
            .child(self.field_description(self.text(cx, keys::tab_appearance::TAB_WIDTH_MODE_DESC)))
            .child(segments)
    }

    fn segment(&self, option: WidthModeOption, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let WidthModeOption {
            id,
            label,
            active,
            mode,
        } = option;
        let text = label.clone();
        let mut segment = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_1()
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
            .on_click(cx.listener(move |this, _, _, cx| this.set_width_mode(mode, cx)))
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

    /// The standard width row: its label and accepted range, the field and
    /// the pixel unit.
    fn standard_width_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH);
        let range = self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH_RANGE);
        let field = self.width_input.as_ref().map(|state| {
            input(
                state,
                InputOptions {
                    disabled: self.saving,
                    theme: Some(self.theme),
                    ..InputOptions::default()
                },
            )
            .id(STANDARD_WIDTH_INPUT_ID)
            .debug_selector(|| STANDARD_WIDTH_INPUT_ID.to_string())
            .w(px(WIDTH_INPUT))
            .test_support()
        });
        div()
            .id(STANDARD_WIDTH_ROW_ID)
            .debug_selector(|| STANDARD_WIDTH_ROW_ID.to_string())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(self.field_label(label))
                    .child(self.field_description(range)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .children(field)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child("px"),
                    ),
            )
            .test_support()
    }

    fn icons_section(
        &self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let section = div()
            .id(ICONS_SECTION_ID)
            .debug_selector(|| ICONS_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(16.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(24.0))
            .child(self.header(
                SHAPES,
                keys::tab_appearance::TAB_ICONS_TITLE,
                Some(keys::tab_appearance::TAB_ICONS_DESC),
                cx,
            ))
            .child(self.icons_switch_row(values.icons_enabled, cx));
        section.test_support()
    }

    fn icons_switch_row(&self, enabled: bool, cx: &mut Context<Self>) -> Div {
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_SHOW);
        let description = self.text(cx, keys::tab_appearance::TAB_ICONS_SHOW_DESC);
        let entity = cx.entity().downgrade();
        let control = switch(
            ICONS_SHOW_SWITCH_ID,
            SwitchState {
                checked: enabled,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.set_icons_enabled(next, cx));
            },
        )
        .track_focus(&self.icons_show_focus)
        .flex_shrink_0()
        .debug_selector(|| ICONS_SHOW_SWITCH_ID.to_string())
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

    /// The group heading: an icon, a title and an optional description.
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

    fn field_label(&self, label: String) -> Div {
        let colors = self.theme.colors;
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label)
    }

    fn field_description(&self, description: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description)
    }
}

/// The banner that shows a failed write above the groups.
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
