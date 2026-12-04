//! Toasts matching `src/components/ui/toast.tsx` and `ui/toaster.tsx`.
//!
//! The dismiss timer, the three-toast limit and the newest-first order belong
//! to the owner; this module draws the viewport and reports a dismiss click.

use crate::components::icons::X;
use crate::components::surface::{css_opacity, shadow_lg};
use crate::tokens::color::Hsl;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;
use gpui_kit::{
    App, Div, FontWeight, InteractiveElement, ParentElement, Role, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, svg,
};

const VIEWPORT_ID: &str = "toast-viewport";
/// `max-w-[380px]`, gap-2 and the 12 px inset of the React viewport.
const VIEWPORT_WIDTH: f32 = 380.0;
const VIEWPORT_INSET: f32 = 12.0;
/// Tailwind's `green-700`/`green-800`, which the success variant hard-codes
/// rather than taking from the theme.
const GREEN_700: Hsl = Hsl::new(142.0, 72.0, 29.0);
const GREEN_800: Hsl = Hsl::new(143.0, 64.0, 24.0);
/// `text-red-300`/`text-green-100` of the variant close buttons, and the
/// `text-red-50` they hover to.
const RED_300: Hsl = Hsl::new(0.0, 93.0, 82.0);
const RED_50: Hsl = Hsl::new(0.0, 86.0, 97.0);
const GREEN_100: Hsl = Hsl::new(141.0, 84.0, 93.0);
const WHITE: Hsl = Hsl::new(0.0, 0.0, 100.0);

/// The `variant` prop of the React toast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastVariant {
    Default,
    Destructive,
    Success,
}

/// One toast. The owner assigns `id`, which names the element selectors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub variant: ToastVariant,
    pub title: String,
    pub description: Option<String>,
}

/// The stack at the top right, or `None` when there is nothing to show.
///
/// `on_dismiss` is called with the item's id when its close button is pressed.
pub fn toast_viewport(
    items: &[ToastItem],
    theme: Theme,
    typography: UiTypography,
    close_label: String,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + Clone + 'static,
) -> Option<Stateful<Div>> {
    if items.is_empty() {
        return None;
    }
    let mut viewport = div()
        .id(VIEWPORT_ID)
        .debug_selector(|| VIEWPORT_ID.to_string())
        // The owner places the viewport; it anchors to that container's top
        // right corner the way the React `fixed` viewport anchors to the window.
        .absolute()
        .top(px(VIEWPORT_INSET))
        .right(px(VIEWPORT_INSET))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w(px(VIEWPORT_WIDTH));
    for item in items {
        viewport = viewport.child(toast_item(
            item,
            theme,
            typography,
            &close_label,
            on_dismiss.clone(),
        ));
    }
    Some(viewport)
}

/// The fill, border, text and close colours of a variant.
fn colors_for(variant: ToastVariant, theme: Theme) -> (Hsl, Hsl, Hsl, Hsl, Hsl) {
    let colors = theme.colors;
    match variant {
        ToastVariant::Default => (
            colors.popover,
            colors.border,
            colors.popover_foreground,
            colors.foreground,
            colors.foreground,
        ),
        ToastVariant::Destructive => (
            colors.destructive,
            colors.destructive,
            colors.destructive_foreground,
            RED_300,
            RED_50,
        ),
        ToastVariant::Success => {
            let (fill, border) = if theme.uses_dark_variant() {
                (GREEN_800, GREEN_800)
            } else {
                (GREEN_700, GREEN_700)
            };
            (fill, border, WHITE, GREEN_100, WHITE)
        }
    }
}

fn toast_item(
    item: &ToastItem,
    theme: Theme,
    typography: UiTypography,
    close_label: &str,
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (fill, border, foreground, close, close_hover) = colors_for(item.variant, theme);
    let (title_size, title_line) = typography.sm();
    let (body_size, body_line) = typography.xs();
    let id = item.id;
    let item_selector = format!("toast-item-{id}");
    let dismiss_selector = format!("toast-dismiss-{id}");
    let close_label = close_label.to_string();
    let mut content = div().flex().flex_col().gap(px(4.0)).child(
        div()
            .text_size(title_size)
            .line_height(title_line)
            .font_weight(FontWeight(600.0))
            .child(item.title.clone()),
    );
    if let Some(description) = &item.description {
        content = content.child(
            div()
                .text_size(body_size)
                .line_height(body_line)
                .opacity(css_opacity(0.9))
                .child(description.clone()),
        );
    }
    div()
        .id(format!("toast-item-{id}"))
        .debug_selector(move || item_selector.clone())
        .relative()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .overflow_hidden()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(border, 1.0))
        .p(px(16.0))
        .pr(px(24.0))
        .bg(hsla(fill, 1.0))
        .text_color(hsla(foreground, 1.0))
        .shadow(shadow_lg())
        .role(Role::Status)
        .aria_label(item.title.clone())
        .child(content)
        .child(
            div()
                .id(format!("toast-dismiss-{id}"))
                .debug_selector(move || dismiss_selector.clone())
                .absolute()
                .top(px(8.0))
                .right(px(8.0))
                .p(px(4.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_color(hsla(close, 1.0))
                .hover(move |style| style.text_color(hsla(close_hover, 1.0)))
                .role(Role::Button)
                .aria_label(close_label)
                .on_click(move |_, window, cx| on_dismiss(id, window, cx))
                // The icon inherits the button's text colour, so hover
                // recolours it with the same rule as the hit area.
                .child(svg().data(X).size(px(16.0))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::palette::DARK;

    #[test]
    fn an_empty_stack_draws_nothing() {
        let viewport = toast_viewport(
            &[],
            DARK,
            UiTypography::default(),
            "Close".into(),
            |_, _, _| {},
        );
        assert!(viewport.is_none());
    }

    #[test]
    fn variants_use_the_stylesheet_colours() {
        let (fill, border, foreground, _, _) = colors_for(ToastVariant::Destructive, DARK);
        assert_eq!(fill, DARK.colors.destructive);
        assert_eq!(border, DARK.colors.destructive);
        assert_eq!(foreground, DARK.colors.destructive_foreground);

        let (fill, _, _, _, _) = colors_for(ToastVariant::Success, DARK);
        assert_eq!(fill, GREEN_800);
        let light = crate::tokens::palette::LIGHT;
        let (fill, _, _, _, _) = colors_for(ToastVariant::Success, light);
        assert_eq!(fill, GREEN_700);
    }
}
