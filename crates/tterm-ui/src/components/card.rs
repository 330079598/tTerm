//! Card surfaces matching `src/components/ui/card.tsx`.

use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use gpui_kit::{Div, Styled, div, px};

/// `Card`: `bg-card text-card-foreground rounded-xl border`.
///
/// The caller adds the padding its variant needs, the way `CardHeader` and
/// `CardContent` do in React.
pub fn card(theme: Theme) -> Div {
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .rounded(px(12.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
}

/// The surface a settings row paints under its content.
///
/// `SettingsRow` overrides `Card` with `border-transparent` and adds
/// `CardContent`'s `p-4`; the row keeps a half-alpha border so it still reads
/// as a separate surface on a card-coloured page.
pub fn card_row_surface(theme: Theme) -> Div {
    let colors = theme.colors;
    div()
        .rounded(px(12.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 0.5))
        .bg(hsla(colors.card, theme.card_alpha()))
        .text_color(hsla(colors.card_foreground, 1.0))
        .p(px(16.0))
}
