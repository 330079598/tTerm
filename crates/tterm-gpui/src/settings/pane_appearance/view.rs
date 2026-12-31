//! Rendering for the Split panes and Saved layouts groups.
//!
//! Each row is the shared `SettingsRow` card, so the groups keep the reference
//! layout: a titled section over full-width rows with the control on the right.
//! A saved layout takes a generated row id, which `settings_row` cannot carry
//! because its id is a `&'static str`, so those rows are built from the same
//! card surface and spacing.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card_row_surface;
use tterm_ui::components::icons::{
    LAYOUT_TEMPLATE, PANELS_TOP_LEFT, TRASH_2, TRIANGLE_ALERT, icon,
};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

/// The wrapper that stacks the two groups the way the reference page does.
const ROOT_ID: &str = "settings-appearance-panes-root";
/// The size of a saved layout's miniature drawing, from the reference row.
const PREVIEW_WIDTH: f32 = 36.0;
const PREVIEW_HEIGHT: f32 = 24.0;

impl PaneAppearanceSetting {
    /// Renders the Split panes group and the saved layouts below it.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        let typography = self.typography(cx);
        let mut section = div()
            .id(ROOT_ID)
            .debug_selector(|| ROOT_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(ERROR_ID, self.theme, typography, &error));
        }
        section
            .child(self.panes_section(&values, cx))
            .child(self.templates_section(&values, typography, cx))
    }

    fn panes_section(
        &self,
        values: &PaneAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let rows = vec![
            self.headers_row(values, cx).into_any_element(),
            self.dim_row(values, typography, cx).into_any_element(),
        ];
        settings_section(
            SettingsSectionSpec {
                id: PANES_SECTION_ID,
                icon: Some(PANELS_TOP_LEFT),
                title: self.text(cx, keys::window_appearance::PANES),
                description: Some(self.text(cx, keys::window_appearance::PANES_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    fn headers_row(&self, values: &PaneAppearanceValues, cx: &mut Context<Self>) -> Stateful<Div> {
        let typography = self.typography(cx);
        let label = self.text(cx, keys::window_appearance::PANE_HEADERS);
        let entity = cx.entity().downgrade();
        let control = switch(
            PANE_HEADERS_SWITCH_ID,
            SwitchState {
                checked: values.show_headers,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.set_show_headers(next, cx));
            },
        )
        .flex_shrink_0()
        .debug_selector(|| PANE_HEADERS_SWITCH_ID.to_string())
        .accessibility_label(label.clone());
        settings_row(SettingsRowSpec {
            id: PANE_HEADERS_ROW_ID,
            title: label,
            description: Some(self.text(cx, keys::window_appearance::PANE_HEADERS_DESC)),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    fn dim_row(
        &self,
        values: &PaneAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let action = self.dim_choices(values.dim_inactive_percent, typography, cx);
        settings_row(SettingsRowSpec {
            id: DIM_INACTIVE_ROW_ID,
            title: self.text(cx, keys::window_appearance::DIM_INACTIVE_PANES),
            description: Some(self.text(cx, keys::window_appearance::DIM_INACTIVE_PANES_DESC)),
            icon: None,
            action: Some(action.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The dimming choices as one segmented control.
    ///
    /// A value set by hand in the config file shows as itself rather than
    /// snapping to the nearest preset, as the reference page does.
    fn dim_choices(
        &self,
        current: u8,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (font_size, line_height) = typography.xs();
        let mut group = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .p(px(2.0))
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        for percent in dim_options(current) {
            let active = percent == current;
            let label = if percent == 0 {
                self.text(cx, keys::window_appearance::DIM_INACTIVE_PANES_OFF)
            } else {
                format!("{percent}%")
            };
            let id = format!("{DIM_OPTION_PREFIX}{percent}");
            let selector = id.clone();
            let aria = label.clone();
            let entity = cx.entity().downgrade();
            let mut option = div()
                .id(id)
                .debug_selector(move || selector.clone())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(6.0))
                .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
                .text_size(font_size)
                .line_height(line_height)
                .font_weight(FontWeight(if active { 500.0 } else { 400.0 }))
                .text_color(hsla(
                    if active {
                        colors.primary
                    } else {
                        colors.muted_foreground
                    },
                    1.0,
                ))
                .cursor_pointer()
                .role(Role::Button)
                .aria_selected(active)
                .aria_label(aria)
                .on_click(move |_, _, app| {
                    let _ =
                        entity.update(app, |this, cx| this.set_dim_inactive_percent(percent, cx));
                });
            if !active {
                option = option.hover(|style| style.bg(hsla(colors.muted, 0.6)));
            }
            group = group.child(option.test_support());
        }
        group
    }

    fn templates_section(
        &self,
        values: &PaneAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut children = Vec::with_capacity(values.templates.len().max(1));
        if values.templates.is_empty() {
            let text = self.text(cx, keys::LAYOUT_TEMPLATES_NONE_SAVED);
            children.push(empty_state(self.theme, typography, text).into_any_element());
        } else {
            for template in &values.templates {
                children.push(
                    self.template_row(template, typography, cx)
                        .into_any_element(),
                );
            }
        }
        settings_section(
            SettingsSectionSpec {
                id: TEMPLATES_SECTION_ID,
                icon: Some(LAYOUT_TEMPLATE),
                title: self.text(cx, keys::LAYOUT_TEMPLATES_SAVED),
                description: Some(self.text(cx, keys::window_appearance::LAYOUT_TEMPLATES_DESC)),
                theme: self.theme,
                typography,
            },
            children,
        )
        .test_support()
    }

    /// One saved layout: its miniature shape, its name, its pane count and the
    /// button that deletes it.
    fn template_row(
        &self,
        template: &PaneLayoutTemplate,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (title_size, title_line) = typography.sm();
        let (body_size, body_line) = typography.xs();
        let row_id = format!("{TEMPLATE_ROW_PREFIX}{}", template.id);
        let selector = row_id.clone();
        let delete_id = format!("{TEMPLATE_DELETE_PREFIX}{}", template.id);
        let delete_selector = delete_id.clone();
        let delete_label =
            self.text_argument(cx, keys::LAYOUT_TEMPLATES_DELETE, "name", &template.name);
        let pane_count = template_pane_count(template);
        let detail = self.text_count(cx, keys::LAYOUT_TEMPLATES_PANE_COUNT, pane_count);
        let preview = template_shape(template)
            .map(|shape| layout_shape(&shape, self.theme).into_any_element());
        let template_id = template.id.clone();
        let entity = cx.entity().downgrade();
        let delete = button(
            delete_id,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || delete_selector.clone())
        .aria_label(delete_label)
        .flex_none()
        .action_icon_if(!self.saving, TRASH_2, hsla(colors.foreground, 1.0), 14.0)
        .on_click(move |_, _, app| {
            let _ = entity.update(app, |this, cx| this.delete_template(&template_id, cx));
        })
        .test_support();
        card_row_surface(self.theme)
            .id(row_id)
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .w(px(PREVIEW_WIDTH))
                            .h(px(PREVIEW_HEIGHT))
                            .children(preview),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(title_size)
                                    .line_height(title_line)
                                    .font_weight(FontWeight(500.0))
                                    .text_color(hsla(colors.foreground, 1.0))
                                    .child(template.name.clone()),
                            )
                            .child(
                                div()
                                    .mt(px(4.0))
                                    .text_size(body_size)
                                    .line_height(body_line)
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(detail),
                            ),
                    ),
            )
            .child(delete)
    }
}

/// The reference page's line for a config with no saved layout.
fn empty_state(theme: Theme, typography: UiTypography, text: String) -> impl IntoElement + use<> {
    let (font_size, line_height) = typography.xs();
    div()
        .id(TEMPLATES_EMPTY_ID)
        .debug_selector(|| TEMPLATES_EMPTY_ID.to_string())
        .px(px(4.0))
        .whitespace_normal()
        .text_size(font_size)
        .line_height(line_height)
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// The banner that shows a failed write above the groups.
fn error_banner(
    id: &'static str,
    theme: Theme,
    typography: UiTypography,
    message: &str,
) -> impl IntoElement + use<> {
    let colors = theme.colors;
    let (font_size, line_height) = typography.xs();
    div()
        .id(id)
        .debug_selector(move || id.to_string())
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
                .text_size(font_size)
                .line_height(line_height)
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
}
