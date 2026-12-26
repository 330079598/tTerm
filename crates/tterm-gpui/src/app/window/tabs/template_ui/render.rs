//! The modal layer and dialog body for the layout picker.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, MouseButton, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_scrim, modal_shadow, modal_surface,
    modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use super::{
    CANCEL_BUTTON_ID, DIALOG_ID, DIALOG_PADDING, DIALOG_RADIUS, DIALOG_WIDTH, TemplateUi,
    feedback_line,
};

impl TemplateUi {
    pub(super) fn dialog(
        &self,
        viewport: gpui_kit::Size<gpui_kit::Pixels>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let title = self.text(cx, keys::LAYOUT_TEMPLATES_TITLE);
        let description = self.text(cx, keys::LAYOUT_TEMPLATES_DESCRIPTION);
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let mut content = div()
            .id(DIALOG_ID)
            .debug_selector(|| DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .aria_description(description.clone())
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, 720.0))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .text_color(hsla(theme.colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(self.builtin_section(cx))
            .child(self.saved_section(cx))
            .child(self.save_section(cx));
        if let Some(feedback) = &self.feedback {
            content = content.child(feedback_line(feedback.clone(), theme));
        }
        content = content.child(
            div().flex().justify_end().child(
                button(
                    CANCEL_BUTTON_ID,
                    cancel.clone(),
                    Variant::Outline,
                    ButtonSize::Default,
                    ButtonState::default(),
                    theme,
                )
                .debug_selector(|| CANCEL_BUTTON_ID.to_string())
                .role(Role::Button)
                .aria_label(cancel)
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            ),
        );
        // The focus trap needs a stateful frame around the scrolling viewport.
        div()
            .id("layout-template-dialog-frame")
            .child(ScrollContainer::with_vertical_scrollbar(DIALOG_ID, content))
    }
}

impl Render for TemplateUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || self.target.is_none() {
            return div();
        }
        let dialog = self.dialog(window.viewport_size(), cx);
        let trapped = dialog.focus_trap("layout-template-focus-trap", &self.focus_handle);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(self.theme))
            .on_any_mouse_down(cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(trapped),
            )
    }
}
