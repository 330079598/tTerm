//! The panel's primary and destructive action buttons.

use gpui_kit::prelude::*;
use gpui_kit::{CursorStyle, Div, FontWeight, Role, Stateful, div, px};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::layout::CONTROL_RADIUS;

/// Whether an action button is the panel's primary fill or its red live fill.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ActionTone {
    Primary,
    Destructive,
}

/// The shared action button used by the command editor and live controls.
pub(super) fn panel_button(
    theme: Theme,
    id: &'static str,
    label: String,
    icon_data: &'static [u8],
    icon_size: f32,
    tone: ActionTone,
    disabled: bool,
) -> Stateful<Div> {
    let colors = theme.colors;
    let (background, foreground) = match tone {
        ActionTone::Primary => (colors.primary, colors.primary_foreground),
        ActionTone::Destructive => (colors.destructive, colors.destructive_foreground),
    };
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .py(px(6.0))
        .px(px(10.0))
        .rounded(px(CONTROL_RADIUS))
        .role(Role::Button)
        .aria_label(label.clone())
        .text_size(px(13.0))
        .line_height(px(17.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(foreground, 1.0))
        .bg(hsla(background, 1.0))
        .opacity(if disabled { 0.45 } else { 1.0 })
        .cursor(if disabled {
            CursorStyle::OperationNotAllowed
        } else {
            CursorStyle::PointingHand
        });
    if tone == ActionTone::Destructive && !disabled {
        button = button.hover(move |style| style.bg(hsla(colors.destructive, 0.88)));
    }
    button
        .action_icon_if(!disabled, icon_data, hsla(foreground, 1.0), icon_size)
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(17.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(foreground, 1.0))
                .child(label),
        )
}
