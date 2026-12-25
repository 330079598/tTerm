//! Token-backed Button primitive. Behavior is local to tterm-ui so component
//! colours never mutate gpui-component's global theme.

use crate::components::surface::{css_backdrop_color, css_color, css_opacity, shadow_xs, surface};
use crate::tokens::gpui::hsla;
use crate::tokens::palette::Colors;
use crate::tokens::theme::Theme;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div, px,
};

/// React's `text-white` destructive variant is independent of theme tokens.
const WHITE: crate::tokens::color::Hsl = crate::tokens::color::Hsl::new(0.0, 0.0, 100.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Default,
    Destructive,
    Outline,
    Secondary,
    Ghost,
    Link,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonSize {
    Default,
    Xs,
    Sm,
    Lg,
    Icon,
    IconXs,
    IconSm,
    IconLg,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ButtonState {
    pub hovered: bool,
    pub focused: bool,
    pub disabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonStyle {
    pub width: f32,
    pub height: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub font_size: f32,
    pub radius: f32,
    pub weight: u16,
    pub line_height: f32,
    pub background: crate::tokens::color::Hsl,
    pub background_alpha: f32,
    pub foreground: crate::tokens::color::Hsl,
    pub border: crate::tokens::color::Hsl,
    pub border_width: f32,
    pub opacity: f32,
    pub ring: Option<crate::tokens::color::Hsl>,
    /// Outer shadow spread in logical pixels, shared with parity snapshots.
    pub ring_spread: f32,
    /// Alpha of the focus ring, including the destructive theme variants.
    pub ring_alpha: f32,
    /// Link decoration follows hover rather than the variant alone.
    pub underline: bool,
}

pub fn style(variant: Variant, size: ButtonSize, state: ButtonState, theme: Theme) -> ButtonStyle {
    let colors = theme.colors;
    let (width, height, padding_x, padding_y, font_size) = dimensions(size);
    let (mut background, mut foreground, border, hover_background) =
        colors_for(variant, colors, theme.uses_dark_variant());
    if state.hovered {
        background = hover_background;
        if matches!(variant, Variant::Outline | Variant::Ghost) {
            foreground = colors.accent_foreground;
        }
    }
    ButtonStyle {
        width,
        height,
        padding_x,
        padding_y,
        font_size,
        radius: 6.0,
        weight: 500,
        line_height: if matches!(size, ButtonSize::Xs) {
            13.8
        } else {
            16.8
        },
        background,
        background_alpha: if matches!(variant, Variant::Link)
            || (matches!(variant, Variant::Ghost) && !state.hovered)
        {
            0.0
        } else if matches!(variant, Variant::Ghost) && theme.uses_dark_variant() {
            0.5
        } else if matches!(variant, Variant::Outline) && theme.uses_dark_variant() {
            if state.hovered { 0.5 } else { 0.3 }
        } else if state.hovered && matches!(variant, Variant::Default | Variant::Destructive) {
            // hover has higher specificity than the :where-based dark variant.
            0.9
        } else if matches!(variant, Variant::Destructive) && theme.uses_dark_variant() {
            0.6
        } else if state.hovered && matches!(variant, Variant::Secondary) {
            0.8
        } else {
            1.0
        },
        foreground,
        border,
        border_width: if matches!(variant, Variant::Outline) && !state.focused {
            1.0
        } else {
            0.0
        },
        opacity: if state.disabled { 0.5 } else { 1.0 },
        ring: state
            .focused
            .then_some(if matches!(variant, Variant::Destructive) {
                colors.destructive
            } else {
                colors.ring
            }),
        ring_alpha: if matches!(variant, Variant::Destructive) {
            if theme.uses_dark_variant() { 0.4 } else { 0.2 }
        } else {
            0.5
        },
        underline: matches!(variant, Variant::Link) && state.hovered,
        ring_spread: if state.focused { 3.0 } else { 0.0 },
    }
}

/// The fill an `Outline` button paints.
///
/// Opaque themes composite the translucent variant over the page background,
/// which keeps the 1 px border crisp. A glass theme keeps the fill
/// translucent at the card alpha so the button does not turn into a solid
/// block on a card.
fn outline_fill(computed: ButtonStyle, theme: Theme, hovered: bool) -> Hsla {
    let card_alpha = theme.card_alpha();
    if card_alpha >= 1.0 {
        return css_backdrop_color(
            computed.background,
            computed.background_alpha,
            theme.colors.background,
        );
    }
    let alpha = if theme.uses_dark_variant() {
        computed.background_alpha * card_alpha
    } else if hovered {
        (card_alpha + 0.08).min(1.0)
    } else {
        card_alpha
    };
    css_color(computed.background, alpha)
}

/// The fill a button's own hover overlay paints, if its variant fills at all.
///
/// `Link` only underlines its label. `Outline` uses the variant fill, while
/// the other variants paint their hover fill directly.
fn hover_background(variant: Variant, hovered: ButtonStyle, theme: Theme) -> Option<Hsla> {
    match variant {
        Variant::Link => None,
        Variant::Outline => Some(outline_fill(hovered, theme, true)),
        _ => Some(css_color(hovered.background, hovered.background_alpha)),
    }
}

/// Pointer feedback a resting button adds without its caller's help.
struct HoverFeedback {
    /// The group the overlay and label paint inside, named after the button's id.
    group: SharedString,
    /// The overlay fill, absent for variants that only restyle the label.
    fill: Option<Hsla>,
    /// The label colour the pointer switches to.
    foreground: crate::tokens::color::Hsl,
    /// Whether the pointer underlines the label.
    underline: bool,
}

/// Paints the pointer fill just above the resting surface.
///
/// The overlay has no fill until its own group is hovered, so a resting button
/// paints no extra quad. The radius follows the fill inside the button border.
fn hover_overlay(feedback: &HoverFeedback, radius: f32) -> impl IntoElement {
    let overlay = div().absolute().inset_0().rounded(px(radius.max(0.0)));
    match feedback.fill {
        Some(fill) => overlay.group_hover(feedback.group.clone(), move |style| style.bg(fill)),
        None => overlay,
    }
}

/// Builds a button. The result is a stateful `Div`, so callers attach
/// `on_click` and icon children; an empty label adds no text node, which keeps
/// icon-only buttons centred the way React's `size="icon*"` buttons are.
///
/// A button that reports a resting state adds its own pointer feedback: a
/// cursor, a hover fill, and the label colour and underline that hover uses.
/// The label takes them from the button's hover group rather than its hover
/// style, because callers add a `.hover(...)` of their own to the returned
/// element.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    variant: Variant,
    size: ButtonSize,
    state: ButtonState,
    theme: Theme,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let computed = style(variant, size, state, theme);
    let background = if variant == Variant::Outline {
        outline_fill(computed, theme, state.hovered)
    } else {
        css_color(computed.background, computed.background_alpha)
    };
    let id: ElementId = id.into();
    // A caller that tracks hover styles the resting surface itself, so the
    // automatic feedback only exists for a button that reports no hover.
    let feedback = if state.disabled || state.hovered {
        None
    } else {
        let hovered = style(
            variant,
            size,
            ButtonState {
                hovered: true,
                ..state
            },
            theme,
        );
        Some(HoverFeedback {
            group: SharedString::from(format!("tterm-btn-hover-{id:?}")),
            fill: hover_background(variant, hovered, theme),
            foreground: hovered.foreground,
            underline: hovered.underline,
        })
    };
    let mut view = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .h(px(computed.height))
        .when(computed.width > 0.0, |this| this.w(px(computed.width)))
        .min_w(px(computed.width))
        .px(px(computed.padding_x))
        .py(px(computed.padding_y))
        .rounded(px(computed.radius))
        .border(px(computed.border_width))
        .border_color(gpui_kit::transparent_black())
        .when(matches!(variant, Variant::Outline), |this| {
            this.shadow(vec![shadow_xs(computed.opacity)])
        })
        .relative()
        .text_color(hsla(computed.foreground, 1.0))
        .text_size(px(computed.font_size))
        .line_height(px(computed.line_height))
        .font_weight(gpui_kit::FontWeight(f32::from(computed.weight)))
        .opacity(css_opacity(computed.opacity))
        .when(!state.disabled, |this| this.cursor_pointer())
        .when_some(feedback.as_ref(), |this, feedback| {
            this.group(feedback.group.clone())
        })
        .child(surface(
            background,
            css_color(computed.border, 1.0),
            computed.border_width,
            computed.radius,
            computed
                .ring
                .map(|ring| (css_color(ring, computed.ring_alpha), computed.ring_spread)),
        ))
        .when_some(feedback.as_ref(), |this, feedback| {
            this.child(hover_overlay(
                feedback,
                computed.radius - computed.border_width,
            ))
        });
    if computed.underline {
        view = view.underline();
    }
    let label = label.into();
    if label.is_empty() {
        return view;
    }
    if let Some(HoverFeedback {
        group,
        foreground,
        underline,
        ..
    }) = feedback
    {
        let foreground = hsla(foreground, 1.0);
        // A keyed element keeps the group's hover state, which layout
        // needs because the label's colour is shaped before paint.
        let label_id = SharedString::from(format!("{group}-label"));
        view.child(
            div()
                .id(label_id)
                .child(label)
                .group_hover(group, move |style| {
                    let style = style.text_color(foreground);
                    if underline { style.underline() } else { style }
                }),
        )
    } else {
        view.child(label)
    }
}

fn dimensions(size: ButtonSize) -> (f32, f32, f32, f32, f32) {
    match size {
        ButtonSize::Default => (0.0, 36.0, 16.0, 8.0, 14.0),
        ButtonSize::Xs => (0.0, 24.0, 8.0, 0.0, 12.0),
        ButtonSize::Sm => (0.0, 32.0, 12.0, 0.0, 14.0),
        ButtonSize::Lg => (0.0, 40.0, 24.0, 0.0, 14.0),
        ButtonSize::Icon => (36.0, 36.0, 0.0, 0.0, 14.0),
        ButtonSize::IconXs => (24.0, 24.0, 0.0, 0.0, 14.0),
        ButtonSize::IconSm => (32.0, 32.0, 0.0, 0.0, 14.0),
        ButtonSize::IconLg => (40.0, 40.0, 0.0, 0.0, 14.0),
    }
}

fn colors_for(
    variant: Variant,
    colors: Colors,
    dark_variant: bool,
) -> (
    crate::tokens::color::Hsl,
    crate::tokens::color::Hsl,
    crate::tokens::color::Hsl,
    crate::tokens::color::Hsl,
) {
    match variant {
        Variant::Default => (
            colors.primary,
            colors.primary_foreground,
            colors.primary,
            colors.primary,
        ),
        Variant::Destructive => (
            colors.destructive,
            WHITE,
            colors.destructive,
            colors.destructive,
        ),
        Variant::Outline => (
            if dark_variant {
                colors.input
            } else {
                colors.background
            },
            colors.foreground,
            if dark_variant {
                colors.input
            } else {
                colors.border
            },
            if dark_variant {
                colors.input
            } else {
                colors.accent
            },
        ),
        Variant::Secondary => (
            colors.secondary,
            colors.secondary_foreground,
            colors.secondary,
            colors.secondary,
        ),
        Variant::Ghost => (
            colors.background,
            colors.foreground,
            colors.background,
            colors.accent,
        ),
        Variant::Link => (
            colors.background,
            colors.primary,
            colors.background,
            colors.background,
        ),
    }
}

#[cfg(test)]
mod tests;
