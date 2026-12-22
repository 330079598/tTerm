//! A row of colour swatches, matching `src/components/ui/color-swatches.tsx`.
//!
//! The React row ends in an `<input type="color">`, which opens the system
//! colour picker. GPUI has no such control, so the last swatch opens a compact
//! `#rrggbb` field instead: the user types six hexadecimal digits and presses
//! Enter, and the row reports the colour like any other swatch. That keeps
//! every colour reachable without a platform dialog.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, px,
};

use super::paint;
use super::tab_icons::parse_hex_color;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;

/// The preset colours both colour pickers offer, from `src/lib/tabIcons.ts`.
pub const TAB_ICON_COLORS: [&str; 10] = [
    "#3b9ae1", "#2bb3a3", "#4caf7a", "#d4a72c", "#e9853a", "#f05133", "#e5534b", "#db61a2",
    "#a371f7", "#8b949e",
];

/// The colours of the conic rainbow the custom swatch shows before a custom
/// colour is picked, from the stylesheet's `conic-gradient`.
const RAINBOW: [u32; 5] = [0xe5534b, 0xd4a72c, 0x4caf7a, 0x3b9ae1, 0xa371f7];

/// The swatch edge (`h-6 w-6`), its border (`border-2`), and the dot inside it
/// (`h-4 w-4`).
const SWATCH: f32 = 24.0;
const SWATCH_BORDER: f32 = 2.0;
const DOT: f32 = 16.0;
/// `gap-1.5` between the swatches.
const GAP: f32 = 6.0;
/// The digits of a `#rrggbb` value after its hash.
const HEX_DIGITS: usize = 6;

/// The key context that keeps hex field bindings ahead of ancestor capture handlers.
const HEX_CONTEXT: &str = "TTermColorSwatchesHex";

gpui_kit::actions!(color_swatches, [CommitHex, CancelHex]);

/// Registers the hex field bindings during application setup and after rebuilding the keymap.
pub(crate) fn init(cx: &mut gpui_kit::App) {
    cx.bind_keys([
        KeyBinding::new("enter", CommitHex, Some(HEX_CONTEXT)),
        KeyBinding::new("escape", CancelHex, Some(HEX_CONTEXT)),
    ]);
}

/// A callback reporting a newly chosen colour: `#rrggbb`, or `""` for none.
///
/// The row updates itself before calling it, and the call is deferred to the
/// end of the effect cycle, so the owner may write this row's value back from
/// the callback without re-entering it.
pub type ColorChangeHandler = Rc<dyn Fn(&str, &mut App)>;

/// Everything a [`ColorSwatches`] row needs.
pub struct ColorSwatchesProps {
    /// The element identity, and the prefix of every swatch's id.
    pub id: SharedString,
    /// The chosen colour as `#rrggbb`, or `""` for the empty choice.
    pub value: SharedString,
    /// The preset colours, as `#rrggbb`.
    pub colors: Vec<SharedString>,
    /// Names the group for assistive technology.
    pub label: SharedString,
    /// Names the swatch that picks "no colour".
    pub empty_label: SharedString,
    /// What the empty swatch shows inside, such as a crossed-out mark or the
    /// theme's own colour dot.
    pub empty_preview: Option<Rc<dyn Fn() -> AnyElement>>,
    /// Names the swatch that opens the hex field.
    pub custom_label: SharedString,
    /// Reports the colour the user picked.
    pub on_change: ColorChangeHandler,
    pub theme: Theme,
    pub typography: UiTypography,
}

/// A row of round swatches: no colour, the presets, and a custom colour.
pub struct ColorSwatches {
    props: ColorSwatchesProps,
    /// Whether the custom swatch's hex field is open.
    hex_open: bool,
    /// The digits typed into the hex field, without their hash.
    hex: String,
    focus: FocusHandle,
    /// Where keyboard focus stood when the hex field opened, so closing it
    /// keeps focus inside the enclosing dialog or page.
    restore_focus: Option<FocusHandle>,
}

impl ColorSwatches {
    /// A row for `props`, with the hex field closed.
    pub fn new(props: ColorSwatchesProps, cx: &mut Context<Self>) -> Self {
        let hex = hex_digits(&props.value);
        Self {
            props,
            hex_open: false,
            hex,
            focus: cx.focus_handle(),
            restore_focus: None,
        }
    }

    /// The chosen colour as `#rrggbb`, or `""`.
    pub fn value(&self) -> &str {
        &self.props.value
    }

    /// Whether the chosen colour is outside the presets.
    pub fn is_custom(&self) -> bool {
        let value = self.value();
        !value.is_empty() && !self.props.colors.iter().any(|color| color == value)
    }

    /// Whether the hex field is open.
    pub fn hex_open(&self) -> bool {
        self.hex_open
    }

    /// The digits in the hex field, without their hash.
    pub fn hex_text(&self) -> &str {
        &self.hex
    }

    /// Replaces the shown value, as an owner that resets the setting does.
    pub fn set_value(&mut self, value: impl AsRef<str>, cx: &mut Context<Self>) {
        let value = value.as_ref();
        if value == self.value() {
            return;
        }
        self.props.value = SharedString::from(value);
        self.hex = hex_digits(value);
        cx.notify();
    }

    /// Opens the hex field on the current colour and focuses it.
    pub fn open_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_focus = window.focused(cx).filter(|focus| focus != &self.focus);
        self.hex = hex_digits(self.value());
        self.hex_open = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Closes the hex field and returns focus to the enclosing surface.
    pub fn close_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hex_open = false;
        if let Some(previous) = self.restore_focus.take() {
            previous.focus(window, cx);
        } else if self.focus.is_focused(window) {
            window.blur(cx);
        }
        cx.notify();
    }

    /// Reports `value` as the chosen colour.
    ///
    /// The row takes the value itself, so it never shows a colour the owner
    /// rejected, and the handler runs after the row's borrow is released.
    pub fn choose(&mut self, value: &str, cx: &mut Context<Self>) {
        self.props.value = SharedString::from(value);
        self.hex = hex_digits(value);
        self.hex_open = false;
        let on_change = self.props.on_change.clone();
        let reported = value.to_string();
        cx.notify();
        cx.defer(move |cx| on_change(&reported, cx));
    }

    /// Commits what the hex field says, if it is a complete colour.
    fn commit_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(color) = complete_hex(&self.hex) else {
            return;
        };
        self.choose(&color, cx);
        self.close_hex(window, cx);
    }

    /// Applies one key press in the hex field.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "backspace" => {
                self.hex.pop();
                cx.notify();
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.commit_hex(window, cx);
            }
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_hex(window, cx);
            }
            _ => {
                let Some(text) = event.keystroke.key_char.as_deref() else {
                    return;
                };
                let mut changed = false;
                for character in text.chars() {
                    changed |= self.push_digit(character);
                }
                if changed {
                    cx.notify();
                }
            }
        }
    }

    /// Appends `character` when it is a hex digit the value still has room
    /// for.
    fn push_digit(&mut self, character: char) -> bool {
        if !character.is_ascii_hexdigit() || self.hex.len() >= HEX_DIGITS {
            return false;
        }
        self.hex.push(character.to_ascii_lowercase());
        true
    }
}

/// The digits of a `#rrggbb` value, or nothing for another string.
fn hex_digits(value: &str) -> String {
    value
        .strip_prefix('#')
        .filter(|digits| is_complete(digits))
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// `#` and the digits, once all six of them are there.
fn complete_hex(digits: &str) -> Option<String> {
    is_complete(digits).then(|| format!("#{}", digits.to_ascii_lowercase()))
}

/// Whether `digits` is a complete `rrggbb` value.
fn is_complete(digits: &str) -> bool {
    digits.len() == HEX_DIGITS && digits.chars().all(|digit| digit.is_ascii_hexdigit())
}

/// The colour of `value`, or a transparent fill for a malformed one.
fn color_of(value: &str) -> Hsla {
    parse_hex_color(value).unwrap_or_else(gpui_kit::transparent_black)
}

/// One button of the row.
struct Swatch {
    id: SharedString,
    label: SharedString,
    selected: bool,
    /// Whether the button draws its border at all, which the presets do not
    /// until they are chosen.
    bordered: bool,
    content: AnyElement,
}

impl ColorSwatches {
    /// The round border colour of a swatch, from the `border-primary`,
    /// `border-border` and `border-transparent` rules.
    fn border_color(&self, swatch: &Swatch) -> Hsla {
        let colors = self.props.theme.colors;
        if swatch.selected {
            hsla(colors.primary, 1.0)
        } else if swatch.bordered {
            hsla(colors.border, 1.0)
        } else {
            gpui_kit::transparent_black()
        }
    }

    /// One swatch button.
    fn button(
        &self,
        swatch: Swatch,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let border = self.border_color(&swatch);
        div()
            .id(swatch.id)
            .role(Role::RadioButton)
            .aria_label(swatch.label)
            .aria_selected(swatch.selected)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(SWATCH))
            .rounded_full()
            .border(px(SWATCH_BORDER))
            .border_color(border)
            .child(swatch.content)
            .on_click(on_click)
            // Opts the button into headless observation, so a UI test can
            // press it by the id its caller gave the row.
            .test_support()
    }

    /// A 16 px dot in `color`.
    fn dot(&self, color: Hsla) -> Div {
        div().size(px(DOT)).rounded_full().bg(color).flex_none()
    }

    /// The rainbow the custom swatch shows before a custom colour is picked.
    fn rainbow(&self) -> AnyElement {
        let step = 360.0 / RAINBOW.len() as f32;
        paint::still_canvas(
            gpui_kit::Size {
                width: px(DOT),
                height: px(DOT),
            },
            move |bounds, window| {
                let centre = paint::centre(bounds);
                let radius = paint::half_extent(bounds);
                let shapes = RAINBOW
                    .iter()
                    .enumerate()
                    .map(|(index, hex)| {
                        paint::pie(
                            centre,
                            radius,
                            index as f32 * step,
                            step,
                            Hsla::from(gpui_kit::rgb(*hex)),
                        )
                    })
                    .collect();
                paint::paint_all(shapes, window);
            },
        )
    }

    /// The hex field the custom swatch opens.
    fn hex_field(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.props.theme.colors;
        let (font_size, line_height) = self.props.typography.xs();
        let focused = self.focus.is_focused(window);
        let preview = complete_hex(&self.hex).map(|color| self.dot(color_of(&color)));
        div()
            .id(ElementId::Name(format!("{}-hex", self.props.id).into()))
            .track_focus(&self.focus)
            .key_context(HEX_CONTEXT)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(SWATCH))
            .px(px(6.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(if focused { colors.ring } else { colors.input }, 1.0))
            .text_size(font_size)
            .line_height(line_height)
            .text_color(hsla(colors.foreground, 1.0))
            .child(format!("#{}", self.hex))
            .children(preview)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            )
            .on_action(cx.listener(|this, _: &CommitHex, window, cx| this.commit_hex(window, cx)))
            .on_action(cx.listener(|this, _: &CancelHex, window, cx| this.close_hex(window, cx)))
            .on_key_down(cx.listener(|this, event, window, cx| this.key_down(event, window, cx)))
            .test_support()
    }
}

impl Render for ColorSwatches {
    fn render(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let value = self.props.value.clone();
        let empty_selected = value.is_empty();
        let empty_preview = self.props.empty_preview.clone();
        let empty_content = match &empty_preview {
            Some(preview) => preview(),
            None => self.dot(gpui_kit::transparent_black()).into_any_element(),
        };
        let empty = Swatch {
            id: SharedString::from(format!("{}-empty", self.props.id)),
            label: self.props.empty_label.clone(),
            selected: empty_selected,
            bordered: true,
            content: empty_content,
        };
        let mut row = div()
            .id(ElementId::Name(format!("{}-row", self.props.id).into()))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(GAP))
            .role(Role::RadioGroup)
            .aria_label(self.props.label.clone())
            .child(self.button(empty, cx.listener(|this, _, _, cx| this.choose("", cx))));
        for preset in &self.props.colors {
            let color = preset.clone();
            let swatch = Swatch {
                id: SharedString::from(format!("{}-{}", self.props.id, preset)),
                label: preset.clone(),
                selected: value == *preset,
                bordered: false,
                content: self.dot(color_of(preset)).into_any_element(),
            };
            row = row.child(self.button(
                swatch,
                cx.listener(move |this, _, _, cx| this.choose(&color, cx)),
            ));
        }
        let custom = if self.is_custom() {
            self.dot(color_of(self.value())).into_any_element()
        } else {
            self.rainbow()
        };
        let custom = Swatch {
            id: SharedString::from(format!("{}-custom", self.props.id)),
            label: self.props.custom_label.clone(),
            selected: self.is_custom(),
            bordered: true,
            content: custom,
        };
        row = row.child(self.button(
            custom,
            cx.listener(|this, _, window, cx| {
                if this.hex_open {
                    this.close_hex(window, cx);
                } else {
                    this.open_hex(window, cx);
                }
            }),
        ));
        row.when(self.hex_open, |row| row.child(self.hex_field(window, cx)))
    }
}

#[cfg(test)]
mod tests;
