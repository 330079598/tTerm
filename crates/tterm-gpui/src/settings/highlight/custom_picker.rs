//! The panel a rule's custom color opens: the shared saturation and lightness
//! plane over its hue strip, with Cancel and Done.
//!
//! Dragging writes the color into the custom `#rrggbb` field without saving
//! it, so the page writes the configuration once per pick instead of once per
//! drag step. Done saves what the field holds the way Enter does; Cancel and
//! Escape put back the color the rule held when the panel opened, even if the
//! field saved in between because it lost focus.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, ElementId, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_terminal::keyword_highlight::resolve_highlight_color;
use tterm_terminal_view::view::highlight::palette_to_highlight_palette;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::hsl_area::{
    Hsl, HslAreaLabels, HslAreaSpec, hex_of_hsl, hsl_area, hsl_of_hex, normalize_hex,
};
use tterm_ui::tokens::gpui::hsla;

use super::HighlightSetting;
use super::color_picker::{HighlightColorField, field_prefix};

/// The color the panel opens on when the rule holds none it can resolve.
const FALLBACK: &str = "#3b9ae1";
const PANEL_MAX_WIDTH: f32 = 320.0;
const PLANE_HEIGHT: f32 = 120.0;

/// The open panel of one color field.
pub(super) struct CustomPicker {
    field: HighlightColorField,
    hsl: Hsl,
    /// The color the rule held when the panel opened, which Cancel restores.
    baseline: Option<String>,
}

/// The debug selector of a field's picker panel.
fn custom_picker_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom-picker", field_prefix(field))
}

/// The prefix of the area's `-plane` and `-hue` selectors.
pub(crate) fn custom_area_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom", field_prefix(field))
}

/// The debug selector of the button that opens a field's panel.
pub(crate) fn custom_toggle_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom-toggle", field_prefix(field))
}

/// The debug selector of a panel's Done button.
pub(crate) fn custom_done_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom-done", field_prefix(field))
}

/// The debug selector of a panel's Cancel button.
pub(crate) fn custom_cancel_id(field: HighlightColorField) -> String {
    format!("highlight-{}-custom-cancel", field_prefix(field))
}

impl HighlightSetting {
    /// Whether `field`'s panel is open.
    pub(super) fn custom_picker_open(&self, field: HighlightColorField) -> bool {
        self.custom_picker
            .as_ref()
            .is_some_and(|picker| picker.field == field)
    }

    /// Opens `field`'s panel on the color its field or rule shows, or closes
    /// it when it is already open.
    pub(super) fn toggle_custom_picker(
        &mut self,
        field: HighlightColorField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.custom_picker_open(field) {
            self.cancel_custom_picker(window, cx);
            return;
        }
        let Some(rule) = self.selected_rule(cx) else {
            return;
        };
        let typed = self
            .custom_input(field)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        let palette = palette_to_highlight_palette(&self.terminal_palette);
        let start = normalize_hex(&typed)
            .or_else(|| resolve_highlight_color(field.color(&rule).as_deref(), &palette))
            .unwrap_or_else(|| FALLBACK.to_string());
        self.custom_picker = Some(CustomPicker {
            field,
            hsl: hsl_of_hex(&start).unwrap_or_default(),
            baseline: field.color(&rule).clone(),
        });
        cx.notify();
    }

    /// Closes the panel and puts back the color the rule held when it opened.
    /// Returns whether a panel was open, so Escape stops here.
    pub(crate) fn cancel_custom_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(picker) = self.custom_picker.take() else {
            return false;
        };
        let field = picker.field;
        if let Some(rule) = self.selected_rule(cx)
            && field.color(&rule) != &picker.baseline
        {
            self.pick_rule_color(field, picker.baseline, window, cx);
        } else if let Some(rule) = self.selected_rule(cx)
            && let Some(input) = self.custom_input(field).cloned()
        {
            let saved = field.custom_text(&rule);
            input.update(cx, |state, cx| state.set_value(saved, window, cx));
        }
        cx.notify();
        true
    }

    /// Saves what the field holds and closes the panel.
    fn finish_custom_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.custom_picker.take() else {
            return;
        };
        self.commit_custom_color(picker.field, window, cx);
        cx.notify();
    }

    /// Moves the handles and writes their color into the field, unsaved.
    fn move_custom_picker(&mut self, hsl: Hsl, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.custom_picker.as_mut() else {
            return;
        };
        if picker.hsl == hsl {
            return;
        }
        picker.hsl = hsl;
        let field = picker.field;
        if let Some(input) = self.custom_input(field).cloned() {
            input.update(cx, |state, cx| state.set_value(hex_of_hsl(hsl), window, cx));
        }
        cx.notify();
    }

    /// The handles' position: the panel's own, unless the user typed a
    /// different complete color into the field since.
    fn custom_picker_position(&self, picker: &CustomPicker, cx: &Context<Self>) -> Hsl {
        let typed = self
            .custom_input(picker.field)
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default();
        match normalize_hex(&typed) {
            Some(hex) if hex != hex_of_hsl(picker.hsl) => hsl_of_hex(&hex).unwrap_or(picker.hsl),
            _ => picker.hsl,
        }
    }

    /// The open panel under `field`'s swatches, if it is that field's.
    pub(super) fn custom_picker_panel(
        &self,
        field: HighlightColorField,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let picker = self.custom_picker.as_ref().filter(|p| p.field == field)?;
        let theme = self.theme;
        let page = cx.entity().downgrade();
        let area = hsl_area(
            HslAreaSpec {
                id: custom_area_id(field).into(),
                hsl: self.custom_picker_position(picker, cx),
                labels: HslAreaLabels {
                    hue: self
                        .text(cx, keys::theme_editor::THEME_EDITOR_COLOR_PICKER_HUE)
                        .into(),
                    saturation_lightness: self
                        .text(
                            cx,
                            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_SATURATION_LIGHTNESS,
                        )
                        .into(),
                },
                theme,
                plane_height: PLANE_HEIGHT,
                disabled: self.saving,
            },
            Rc::new(move |hsl, window, cx| {
                // A drag that outlives the page has nothing to update.
                let _ = page.update(cx, |this, cx| this.move_custom_picker(hsl, window, cx));
            }),
        );
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let done = self.text(cx, keys::theme_editor::THEME_EDITOR_COLOR_PICKER_DONE);
        let panel_id = custom_picker_id(field);
        let selector = panel_id.clone();
        Some(
            div()
                .id(ElementId::Name(panel_id.into()))
                .debug_selector(move || selector)
                .flex()
                .flex_col()
                .gap(px(10.0))
                .w_full()
                .max_w(px(PANEL_MAX_WIDTH))
                .p(px(12.0))
                .rounded(px(8.0))
                .border(px(1.0))
                .border_color(hsla(theme.colors.border, 1.0))
                .bg(hsla(theme.colors.popover, 1.0))
                .child(area)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            button(
                                ElementId::Name(custom_cancel_id(field).into()),
                                cancel,
                                Variant::Outline,
                                ButtonSize::Sm,
                                ButtonState::default(),
                                theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.cancel_custom_picker(window, cx);
                            }))
                            .test_support(),
                        )
                        .child(
                            button(
                                ElementId::Name(custom_done_id(field).into()),
                                done,
                                Variant::Default,
                                ButtonSize::Sm,
                                ButtonState::default(),
                                theme,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.finish_custom_picker(window, cx);
                            }))
                            .test_support(),
                        ),
                ),
        )
    }
}
