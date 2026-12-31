//! Input primitive backed by gpui-component's editable input state.

pub mod caret;

use crate::components::animated_icon::AnimatedIconExt as _;
use crate::components::icons::X;
use crate::components::surface::{css_backdrop_color, css_color, css_opacity, shadow_xs, surface};
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, Entity, InteractiveElement as _, MouseButton, ParentElement, Role,
    Stateful, StatefulInteractiveElement as _, Styled, Window, div, px,
};

/// Presentation options shared by parity fixtures and the future app shell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputOptions {
    pub disabled: bool,
    pub focused: bool,
    pub size: Size,
    pub theme: Option<Theme>,
    /// Right padding in logical pixels: `px-3` by default, wider when a
    /// control such as the password toggle sits over the field's right end.
    pub padding_right: f32,
    /// Field height in logical pixels; the search bar uses the compact 28 px
    /// height from its stylesheet.
    pub height: f32,
}

/// `px-3`.
pub const PADDING_X: f32 = 12.0;

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            disabled: false,
            focused: false,
            size: Size::Medium,
            theme: None,
            padding_right: PADDING_X,
            height: 36.0,
        }
    }
}

/// Presentation resolved once for both painting and parity recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputStyle {
    pub background: crate::tokens::color::Hsl,
    pub background_alpha: f32,
    pub border: crate::tokens::color::Hsl,
    pub foreground: crate::tokens::color::Hsl,
    pub opacity: f32,
    pub padding_right: f32,
}

/// Resolves the production Input rules without changing any global theme.
pub fn style(options: InputOptions) -> InputStyle {
    let theme = options.theme.unwrap_or(crate::tokens::palette::DARK);
    let colors = theme.colors;
    InputStyle {
        background: colors.input,
        background_alpha: if theme.uses_dark_variant() { 0.3 } else { 0.0 },
        border: if options.focused {
            colors.ring
        } else {
            colors.input
        },
        foreground: colors.foreground,
        opacity: if options.disabled { 0.5 } else { 1.0 },
        padding_right: options.padding_right,
    }
}

/// The fill of a composed field's input surface.
///
/// `Input` paints `bg-transparent dark:bg-input/30`, so a light theme shows
/// the page background through the field while a dark theme tints it. A
/// caller that composes an icon or a clear button around gpui-kit's `Input`
/// uses this fill instead of the opacity the dark variant adds. A glass theme
/// keeps the fill translucent so the card shows through.
pub fn field_fill(theme: Theme) -> gpui_kit::Hsla {
    field_fill_at(theme, 1.0)
}

fn field_fill_at(theme: Theme, opacity: f32) -> gpui_kit::Hsla {
    let alpha = if theme.uses_dark_variant() { 0.3 } else { 0.0 };
    if theme.card_alpha() < 1.0 {
        // A glass field stays translucent over the card instead of flattening
        // onto the page background, which would become an opaque block.
        let glass = alpha * css_opacity(opacity) * (0.4 + 0.6 * theme.card_alpha());
        return hsla(theme.colors.input, glass.clamp(0.12, 0.65));
    }
    css_backdrop_color(
        theme.colors.input,
        alpha * css_opacity(opacity),
        theme.colors.background,
    )
}

/// The boxed click handler run when an input's clear button is pressed.
pub type InputClearHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Optional clear button painted on the trailing edge of a single-line input.
pub struct InputClearButton {
    pub id: &'static str,
    pub aria_label: String,
    pub on_click: InputClearHandler,
}

/// Renders the shared 16×16 circular `×` clear button used by composed inputs.
pub fn clear_button(clear: InputClearButton, theme: Theme) -> Stateful<Div> {
    let colors = theme.colors;
    let InputClearButton {
        id,
        aria_label,
        on_click,
    } = clear;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(16.0))
        .h(px(16.0))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(aria_label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, app| on_click(event, window, app))
        .rounded_full()
        .bg(hsla(colors.input, 1.0))
        .hover(move |style| style.bg(hsla(colors.accent, 0.8)))
        .action_icon(X, hsla(colors.muted_foreground, 1.0), 10.0)
}

/// Creates an editable single-line input from a gpui-component state entity.
pub fn input(state: &Entity<InputState>, options: InputOptions) -> gpui_kit::Div {
    input_with_clear(state, options, None)
}

/// Creates an editable single-line input with an optional trailing clear button.
///
/// The clear button is omitted when the field is disabled so a disabled input
/// behaves exactly like [`input`].
pub fn input_with_clear(
    state: &Entity<InputState>,
    options: InputOptions,
    clear: Option<InputClearButton>,
) -> gpui_kit::Div {
    let computed = style(options);
    let theme = options.theme.unwrap_or(crate::tokens::palette::DARK);
    let background = field_fill_at(theme, computed.opacity);
    let clear = clear.filter(|_| !options.disabled);
    let has_clear = clear.is_some();
    let padding_right = if has_clear && computed.padding_right == PADDING_X {
        8.0
    } else {
        computed.padding_right
    };
    // Reset gpui-component's fixed size height (`input_h`) and inner padding
    // (`input_px`/`input_py`) so the editor fills the outer field's interior
    // and stays vertically centered at every height.
    let mut editor = Input::new(state)
        .disabled(options.disabled)
        .with_size(options.size)
        .appearance(false)
        .bordered(false)
        .focus_bordered(false)
        .size_full()
        .min_w_0()
        .p_0()
        .text_color(hsla(computed.foreground, 1.0))
        .opacity(css_opacity(computed.opacity));
    if has_clear {
        editor = editor.flex_1();
    }
    let mut row = div()
        .h(px(options.height))
        .w_full()
        .flex()
        .items_center()
        .pl(px(PADDING_X))
        .pr(px(padding_right))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(gpui_kit::transparent_black())
        .shadow(vec![shadow_xs(computed.opacity)])
        .relative()
        .text_color(hsla(computed.foreground, 1.0))
        .when(has_clear, |row| row.gap(px(6.0)))
        .child(surface(
            background,
            css_color(computed.border, 1.0).opacity(css_opacity(computed.opacity)),
            1.0,
            6.0,
            None,
        ))
        .child(editor);
    if let Some(clear) = clear {
        row = row.child(clear_button(clear, theme));
    }
    row.child(caret::caret_overlay(state, theme, options.disabled))
}

#[cfg(test)]
mod tests;
