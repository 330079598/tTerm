//! The picker panel the custom swatch opens: a preview, the shared
//! saturation and lightness plane over its hue strip, an editable `#rrggbb`
//! field, and Cancel and Done.
//!
//! The field is gpui-component's text input, so typing, pasting, selecting
//! and input methods behave as they do in every other field. Nothing is
//! reported while the user drags or types: Done or Enter reports the colour
//! once, so an owner that saves every change writes one file per pick rather
//! than one per drag step.

use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
    px,
};

use super::{CancelHex, ColorSwatches, CommitHex, HEX_CONTEXT, color_of};
use crate::components::button::{ButtonSize, ButtonState, Variant, button};
use crate::components::hsl_area::{
    Hsl, HslAreaLabels, HslAreaSpec, HslChange, hex_of_hsl, hsl_area, hsl_of_hex, normalize_hex,
    readable_ink,
};
use crate::components::input::{InputOptions, input};
use crate::tokens::gpui::hsla;

/// The colour the panel opens on when the row holds none and offers no
/// preset to start from.
const FALLBACK: &str = "#3b9ae1";
/// The panel's padding, gaps and radius.
const PANEL_PADDING: f32 = 12.0;
const PANEL_GAP: f32 = 10.0;
const PANEL_RADIUS: f32 = 8.0;
/// Wide enough for the plane to be easy to aim at, narrow enough for the
/// rename dialog's icon column.
const PANEL_MAX_WIDTH: f32 = 320.0;
const PLANE_HEIGHT: f32 = 140.0;
/// The preview strip and the hex field share the compact field height.
const FIELD_HEIGHT: f32 = 28.0;
const HEX_FIELD_WIDTH: f32 = 112.0;

/// The open picker's state.
pub(super) struct Picker {
    /// The colour the panel shows, as `#rrggbb`.
    draft: String,
    /// The handles' position, kept apart from `draft` so it never rounds.
    hsl: Hsl,
    input: Entity<InputState>,
    _input_events: Subscription,
}

impl ColorSwatches {
    /// Whether the picker panel is open.
    pub fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    /// The colour the open picker shows, as `#rrggbb`.
    pub fn picker_draft(&self) -> Option<&str> {
        self.picker.as_ref().map(|picker| picker.draft.as_str())
    }

    /// Opens the picker on the current colour and focuses its hex field.
    pub fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            return;
        }
        self.restore_focus = window.focused(cx);
        let draft = normalize_hex(self.value())
            .or_else(|| self.props.colors.first().and_then(|c| normalize_hex(c)))
            .unwrap_or_else(|| FALLBACK.to_string());
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(draft.clone(), window, cx);
            state
        });
        let events = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.take_typed(&text, cx);
            }
        });
        input.update(cx, |state, cx| state.focus(window, cx));
        self.picker = Some(Picker {
            hsl: hsl_of_hex(&draft).unwrap_or_default(),
            draft,
            input,
            _input_events: events,
        });
        cx.notify();
    }

    /// Closes the picker without reporting and returns focus to where it
    /// stood when the picker opened.
    pub fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The hex field and the plane sit inside the panel, so the panel's
        // own handle contains their focus.
        let had_focus = self.picker.is_some() && self.focus.contains_focused(window, cx);
        self.picker = None;
        if let Some(previous) = self.restore_focus.take() {
            previous.focus(window, cx);
        } else if had_focus {
            window.blur(cx);
        }
        cx.notify();
    }

    /// Reports what the hex field says, if it is a colour, and closes the
    /// picker; an incomplete value keeps it open.
    pub(super) fn commit_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &self.picker else {
            return;
        };
        let Some(color) = normalize_hex(&picker.input.read(cx).value()) else {
            return;
        };
        self.close_picker(window, cx);
        self.choose(&color, cx);
    }

    /// Reports the colour the panel shows and closes it.
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(color) = self.picker_draft().map(str::to_string) else {
            return;
        };
        self.close_picker(window, cx);
        self.choose(&color, cx);
    }

    /// Takes a complete colour typed into the hex field; partial input keeps
    /// the last complete one.
    fn take_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let (Some(color), Some(hsl)) = (normalize_hex(text), hsl_of_hex(text)) else {
            return;
        };
        if color == picker.draft {
            return;
        }
        picker.hsl = hsl;
        picker.draft = color;
        cx.notify();
    }

    /// Moves the handles and writes the colour they make into the hex field.
    fn move_handles(&mut self, hsl: Hsl, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        if picker.hsl == hsl {
            return;
        }
        picker.hsl = hsl;
        picker.draft = hex_of_hsl(hsl);
        let draft = picker.draft.clone();
        picker
            .input
            .update(cx, |state, cx| state.set_value(draft, window, cx));
        cx.notify();
    }

    /// The panel under the swatches.
    pub(super) fn picker_panel(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let picker = self.picker.as_ref()?;
        let colors = self.props.theme.colors;
        let row = cx.entity().downgrade();
        let on_change: HslChange = Rc::new(move |hsl, window, cx| {
            // A drag that outlives the row has nothing to update.
            let _ = row.update(cx, |this, cx| this.move_handles(hsl, window, cx));
        });
        let labels = &self.props.picker_labels;
        let area = hsl_area(
            HslAreaSpec {
                id: self.props.id.clone(),
                hsl: picker.hsl,
                labels: HslAreaLabels {
                    hue: labels.hue.clone(),
                    saturation_lightness: labels.saturation_lightness.clone(),
                },
                theme: self.props.theme,
                plane_height: PLANE_HEIGHT,
                disabled: false,
            },
            on_change,
        );
        Some(
            div()
                .id(gpui_kit::ElementId::Name(
                    format!("{}-picker", self.props.id).into(),
                ))
                .track_focus(&self.focus)
                .key_context(HEX_CONTEXT)
                .on_action(cx.listener(|this, _: &CommitHex, window, cx| {
                    this.commit_picker(window, cx);
                }))
                .on_action(cx.listener(|this, _: &CancelHex, window, cx| {
                    this.close_picker(window, cx);
                }))
                .flex()
                .flex_col()
                .gap(px(PANEL_GAP))
                .w_full()
                .max_w(px(PANEL_MAX_WIDTH))
                .p(px(PANEL_PADDING))
                .rounded(px(PANEL_RADIUS))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.popover, 1.0))
                .child(self.preview(&picker.draft))
                .child(area)
                .child(self.footer(picker, cx))
                .test_support(),
        )
    }

    /// A strip in the draft colour that names it in a readable ink.
    fn preview(&self, draft: &str) -> impl IntoElement {
        let (font_size, line_height) = self.props.typography.xs();
        let fill = color_of(draft);
        div()
            .flex()
            .items_center()
            .h(px(FIELD_HEIGHT))
            .px(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(self.props.theme.colors.border, 1.0))
            .bg(fill)
            .font_family("monospace")
            .text_size(font_size)
            .line_height(line_height)
            .text_color(readable_ink(fill))
            .child(draft.to_string())
    }

    /// The hex field, and Cancel and Done.
    fn footer(&self, picker: &Picker, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = self.props.theme;
        let labels = &self.props.picker_labels;
        let id = &self.props.id;
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id(gpui_kit::ElementId::Name(format!("{id}-hex").into()))
                    .flex_none()
                    .w(px(HEX_FIELD_WIDTH))
                    .aria_label(self.props.custom_label.clone())
                    .child(input(
                        &picker.input,
                        InputOptions {
                            theme: Some(theme),
                            height: FIELD_HEIGHT,
                            size: gpui_kit::component::Size::Small,
                            ..InputOptions::default()
                        },
                    ))
                    .test_support(),
            )
            .child(div().flex_1())
            .child(
                button(
                    gpui_kit::ElementId::Name(format!("{id}-cancel").into()),
                    labels.cancel.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.close_picker(window, cx)))
                .test_support(),
            )
            .child(
                button(
                    gpui_kit::ElementId::Name(format!("{id}-done").into()),
                    labels.done.clone(),
                    Variant::Default,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.done(window, cx)))
                .test_support(),
            )
    }
}
