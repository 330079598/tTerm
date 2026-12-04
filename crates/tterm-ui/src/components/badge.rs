//! Badge matching `src/components/ui/badge.tsx`.

use crate::tokens::color::Hsl;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;
use gpui_kit::{Div, FontWeight, ParentElement, SharedString, Styled, div, px, transparent_black};

/// React's `text-white` destructive variant is independent of theme tokens.
const WHITE: Hsl = Hsl::new(0.0, 0.0, 100.0);

/// The `variant` prop of the React badge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadgeVariant {
    Default,
    Secondary,
    Destructive,
    Outline,
}

/// The fill, its alpha, the text colour, and whether the border is painted.
fn colors_for(variant: BadgeVariant, theme: Theme) -> (Hsl, f32, Hsl, bool) {
    let colors = theme.colors;
    match variant {
        BadgeVariant::Default => (colors.primary, 1.0, colors.primary_foreground, false),
        BadgeVariant::Secondary => (colors.secondary, 1.0, colors.secondary_foreground, false),
        // `dark:bg-destructive/60` lightens the pill in a dark theme, and the
        // variant's text stays plain white rather than the token.
        BadgeVariant::Destructive => (
            colors.destructive,
            if theme.uses_dark_variant() { 0.6 } else { 1.0 },
            WHITE,
            false,
        ),
        // `border-border text-foreground` with no fill of its own.
        BadgeVariant::Outline => (colors.background, 0.0, colors.foreground, true),
    }
}

/// A rounded pill: `rounded-full border px-2 py-0.5 text-xs font-medium`.
///
/// Every variant keeps the 1 px border so the outline variant does not make
/// the pill a pixel wider than its filled siblings.
pub fn badge(
    label: impl Into<SharedString>,
    variant: BadgeVariant,
    theme: Theme,
    typography: UiTypography,
) -> Div {
    let (font_size, line_height) = typography.xs();
    let (background, background_alpha, foreground, outline) = colors_for(variant, theme);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .rounded_full()
        .border(px(1.0))
        .border_color(if outline {
            hsla(theme.colors.border, 1.0)
        } else {
            transparent_black()
        })
        .px(px(8.0))
        .py(px(2.0))
        .text_size(font_size)
        .line_height(line_height)
        .font_weight(FontWeight(500.0))
        .text_color(hsla(foreground, 1.0))
        .bg(hsla(background, background_alpha))
        .child(label.into())
}
