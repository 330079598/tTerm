//! The shapes the Notifications cards share: the card surface, its heading, a
//! switch row and the small choice buttons the selectors are made of.
//!
//! Keeping them together lets the four cards and the agent rows match without
//! repeating the reference page's measurements in every file.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, FontWeight, Role, Stateful, Window,
    div, px,
};
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::ERROR_ID;
use super::NotificationSetting;

/// Everything one switch row shows and does.
pub(super) struct SwitchRowSpec<'a> {
    pub(super) switch_id: &'static str,
    pub(super) glyph: &'static [u8],
    pub(super) label: String,
    pub(super) description: String,
    pub(super) checked: bool,
    pub(super) disabled: bool,
    pub(super) focus: &'a FocusHandle,
    /// Extra content placed under the description, such as a numeric field.
    pub(super) extra: Option<AnyElement>,
    pub(super) on_change: fn(&mut NotificationSetting, bool, &mut Context<NotificationSetting>),
}

impl NotificationSetting {
    /// One card: the surface, border and padding the reference page uses.
    pub(super) fn card(&self, id: &'static str) -> Stateful<Div> {
        let colors = self.theme.colors;
        let alpha = self.theme.card_alpha();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
            .bg(hsla(colors.card, alpha))
            .text_color(hsla(colors.card_foreground, 1.0))
            .p(px(16.0))
    }

    /// A card's heading: an icon, a title and an optional description.
    pub(super) fn card_header(
        &self,
        glyph: &'static [u8],
        title_key: TranslationKey,
        description_key: Option<TranslationKey>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let title = self.text(cx, title_key);
        let description = description_key.map(|key| self.text(cx, key));
        let mut column = div().flex().flex_col().gap(px(2.0)).min_w_0().child(
            div()
                .text_size(px(14.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(title),
        );
        if let Some(description) = description {
            column = column.child(self.field_description(description));
        }
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .flex_shrink_0()
                    .mt(px(1.0))
                    .id("settings-icon")
                    .action_icon(glyph, hsla(colors.muted_foreground, 1.0), 16.0),
            )
            .child(column)
    }

    /// One row whose control is a switch.
    pub(super) fn switch_row(
        &self,
        spec: SwitchRowSpec<'_>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let SwitchRowSpec {
            switch_id,
            glyph,
            label,
            description,
            checked,
            disabled,
            focus,
            extra,
            on_change,
        } = spec;
        let colors = self.theme.colors;
        let entity = cx.entity().downgrade();
        let switch_label = label.clone();
        let control = switch(
            switch_id,
            SwitchState {
                checked,
                disabled,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| on_change(this, next, cx));
            },
        )
        .track_focus(focus)
        .flex_shrink_0()
        .debug_selector(move || switch_id.to_string())
        .accessibility_label(switch_label);
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.field_label(label))
            .child(self.field_description(description));
        if let Some(extra) = extra {
            column = column.child(extra);
        }
        let text = div()
            .flex()
            .flex_1()
            .items_start()
            .gap(px(8.0))
            .min_w_0()
            .child(
                div()
                    .flex_shrink_0()
                    .mt(px(1.0))
                    .id("settings-icon")
                    .action_icon(glyph, hsla(colors.muted_foreground, 1.0), 16.0),
            )
            .child(column);
        div()
            .id(format!("{switch_id}-row"))
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .child(text)
            .child(control)
            .test_support()
    }

    pub(super) fn field_label(&self, label: String) -> Div {
        let colors = self.theme.colors;
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label)
    }

    pub(super) fn field_description(&self, description: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description)
    }
}

/// The banner that shows a failed write above the cards.
pub(super) fn error_banner(theme: Theme, message: &str) -> impl IntoElement {
    let colors = theme.colors;
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
        .flex()
        .items_start()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .px(px(12.0))
        .py(px(8.0))
        .child(div().flex_shrink_0().child(icon(
            TRIANGLE_ALERT,
            hsla(colors.destructive, 1.0),
            14.0,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
        .test_support()
}

/// One button of a small choice group, such as a sound or a bell style.
pub(super) fn choice_button(
    id: String,
    label: String,
    active: bool,
    disabled: bool,
    theme: Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let colors = theme.colors;
    let text = label.clone();
    let selector = id.clone();
    let mut button = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .px(px(10.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if active {
                colors.primary
            } else {
                colors.border
            },
            1.0,
        ))
        .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
        .opacity(if disabled { 0.5 } else { 1.0 })
        .role(Role::Button)
        .aria_selected(active)
        .aria_label(label)
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(if active {
            FontWeight(500.0)
        } else {
            FontWeight(400.0)
        })
        .text_color(hsla(
            if active {
                colors.primary
            } else {
                colors.foreground
            },
            1.0,
        ))
        .child(text);
    if !disabled {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(hsla(colors.muted, 0.6)))
            .on_click(on_click);
    }
    button.test_support()
}
