//! Rendering for the Interface and Window groups.
//!
//! Both groups are stacks of `SettingsSection`s, and every row is the shared
//! `SettingsRow` card, so the page keeps the reference layout: a titled group
//! over full-width rows with the control on the right.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{App, Div, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{APP_WINDOW, MONITOR_COG, ROTATE_CCW, TRIANGLE_ALERT, icon};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::slider::{SliderSpec, slider};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

/// The wrapper that stacks the two groups the way the reference page does.
const ROOT_ID: &str = "settings-appearance-window-root";
/// The scale row's slider-and-reset width (`max-w-sm` in the reference page).
const SCALE_CONTROL_WIDTH: f32 = 340.0;
/// The width of a slider that stands alone in its row.
const SLIDER_WIDTH: f32 = 240.0;

impl WindowAppearanceSetting {
    /// Renders the Interface group and, where the platform supports blur, the
    /// Window group below it.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        let mut section = div()
            .id(ROOT_ID)
            .debug_selector(|| ROOT_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            let typography = self.typography(cx);
            section = section.child(error_banner(ERROR_ID, self.theme, typography, &error));
        }
        section = section.child(self.interface_section(&values, cx));
        if crate::app_window::config::is_window_blur_supported(self.platform) {
            section = section.child(self.window_section(&values, cx));
        }
        section
    }

    fn interface_section(
        &self,
        values: &WindowAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let mut rows = vec![
            self.ui_scale_row(values, typography, cx).into_any_element(),
            self.ui_style_row(values, typography, cx).into_any_element(),
        ];
        if values.ui_style == ISLANDS_STYLE {
            rows.push(
                self.island_gap_row(values, typography, cx)
                    .into_any_element(),
            );
        }
        settings_section(
            SettingsSectionSpec {
                id: INTERFACE_SECTION_ID,
                icon: Some(MONITOR_COG),
                title: self.text(cx, keys::window_appearance::INTERFACE),
                description: Some(self.text(cx, keys::window_appearance::INTERFACE_SCALE_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    /// The scale row: the slider, its value and the button that returns it to
    /// 100%.
    fn ui_scale_row(
        &self,
        values: &WindowAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let title = self.text(cx, keys::window_appearance::INTERFACE_SCALE);
        let scale = i32::from(values.ui_scale_percent);
        let entity = cx.entity().downgrade();
        let control = slider(
            SliderSpec {
                id: UI_SCALE_SLIDER_ID,
                label: title.clone(),
                min: UI_SCALE_MIN,
                max: UI_SCALE_MAX,
                step: UI_SCALE_STEP,
                value: scale,
                disabled: false,
                value_text: format!("{scale}%"),
                theme: self.theme,
                typography,
            },
            move |next: i32, _window: &mut Window, app: &mut App| {
                let _ = entity.update(app, |this, cx| this.set_ui_scale(next, cx));
            },
        )
        .flex_1()
        .min_w_0();
        let action = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .w(px(SCALE_CONTROL_WIDTH))
            .child(control)
            .child(self.reset_button(values.ui_scale_percent, cx));
        settings_row(SettingsRowSpec {
            id: UI_SCALE_ROW_ID,
            title,
            description: Some(self.text(cx, keys::window_appearance::INTERFACE_SCALE_RANGE)),
            icon: None,
            action: Some(action.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The Reset button, which writes the 100% scale the reference page uses.
    fn reset_button(&self, scale: u16, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let label = self.text(cx, keys::window_appearance::RESET_SCALE);
        let disabled = scale == UI_SCALE_RESET;
        let entity = cx.entity().downgrade();
        // The icon goes before the label, so the button text is added as a
        // child after the glyph rather than through the label argument.
        button(
            UI_SCALE_RESET_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| UI_SCALE_RESET_ID.to_string())
        .aria_label(label.clone())
        .flex_none()
        .action_icon_if(
            !disabled,
            ROTATE_CCW,
            hsla(self.theme.colors.foreground, 1.0),
            14.0,
        )
        .child(label)
        .on_click(move |_, _, app| {
            let _ = entity.update(app, |this, cx| {
                this.set_ui_scale(i32::from(UI_SCALE_RESET), cx)
            });
        })
        .test_support()
    }

    /// The style row: the classic and islands choices side by side.
    fn ui_style_row(
        &self,
        values: &WindowAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let islands = values.ui_style == ISLANDS_STYLE;
        let classic = self.style_choice(
            UI_STYLE_CLASSIC_ID,
            keys::window_appearance::UI_STYLE_CLASSIC,
            !islands,
            CLASSIC_STYLE,
            cx,
        );
        let islands = self.style_choice(
            UI_STYLE_ISLANDS_ID,
            keys::window_appearance::UI_STYLE_ISLANDS,
            islands,
            ISLANDS_STYLE,
            cx,
        );
        let action = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(classic)
            .child(islands);
        settings_row(SettingsRowSpec {
            id: UI_STYLE_ROW_ID,
            title: self.text(cx, keys::window_appearance::UI_STYLE),
            description: Some(self.text(cx, keys::window_appearance::UI_STYLE_DESC)),
            icon: None,
            action: Some(action.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The islands gap slider, shown only while the Islands style is chosen.
    fn island_gap_row(
        &self,
        values: &WindowAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let gap = i32::from(values.ui_island_gap);
        let entity = cx.entity().downgrade();
        let control = slider(
            SliderSpec {
                id: UI_ISLAND_GAP_SLIDER_ID,
                label: self.text(cx, keys::window_appearance::UI_ISLAND_GAP),
                min: i32::from(*UI_ISLAND_GAP_RANGE.start()),
                max: i32::from(*UI_ISLAND_GAP_RANGE.end()),
                step: 1,
                value: gap,
                disabled: false,
                value_text: format!("{gap}px"),
                theme: self.theme,
                typography,
            },
            move |next: i32, _window: &mut Window, app: &mut App| {
                let _ = entity.update(app, |this, cx| this.set_ui_island_gap(next, cx));
            },
        );
        settings_row(SettingsRowSpec {
            id: UI_ISLAND_GAP_ROW_ID,
            title: self.text(cx, keys::window_appearance::UI_ISLAND_GAP),
            description: Some(self.text(cx, keys::window_appearance::UI_ISLAND_GAP_DESC)),
            icon: None,
            action: Some(div().w(px(SLIDER_WIDTH)).child(control).into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    fn style_choice(
        &self,
        id: &'static str,
        label_key: TranslationKey,
        active: bool,
        style: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = self.text(cx, label_key);
        let entity = cx.entity().downgrade();
        button(
            id,
            label.clone(),
            choice_variant(active),
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .aria_label(label)
        .aria_selected(active)
        .on_click(move |_, _, app| {
            let _ = entity.update(app, |this, cx| this.set_ui_style(style, cx));
        })
        .test_support()
    }

    fn window_section(
        &self,
        values: &WindowAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let mut rows = vec![self.blur_row(values, cx).into_any_element()];
        if values.window_blur {
            if self.platform == Platform::Windows {
                rows.push(self.material_row(values, cx).into_any_element());
            }
            if self.platform == Platform::MacOs {
                rows.push(self.radius_row(values, typography, cx).into_any_element());
            }
            rows.push(self.opacity_row(values, typography, cx).into_any_element());
            rows.push(self.blur_cells_row(values, cx).into_any_element());
        }
        settings_section(
            SettingsSectionSpec {
                id: WINDOW_SECTION_ID,
                icon: Some(APP_WINDOW),
                title: self.text(cx, keys::window_appearance::WINDOW),
                description: None,
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    fn blur_row(&self, values: &WindowAppearanceValues, cx: &mut Context<Self>) -> Stateful<Div> {
        let typography = self.typography(cx);
        let label = self.text(cx, keys::window_appearance::WINDOW_BLUR);
        let entity = cx.entity().downgrade();
        let control = switch(
            WINDOW_BLUR_SWITCH_ID,
            SwitchState {
                checked: values.window_blur,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.set_window_blur(next, cx));
            },
        )
        .flex_shrink_0()
        .debug_selector(|| WINDOW_BLUR_SWITCH_ID.to_string())
        .accessibility_label(label.clone());
        settings_row(SettingsRowSpec {
            id: WINDOW_BLUR_ROW_ID,
            title: label,
            description: Some(self.text(cx, keys::window_appearance::WINDOW_BLUR_DESC)),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The Windows material row: acrylic blurs, mica tints with the wallpaper.
    fn material_row(
        &self,
        values: &WindowAppearanceValues,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let typography = self.typography(cx);
        let mica = values.window_blur_material == MICA_MATERIAL;
        let acrylic = self.material_choice(
            WINDOW_BLUR_MATERIAL_ACRYLIC_ID,
            keys::window_appearance::WINDOW_BLUR_MATERIAL_ACRYLIC,
            !mica,
            ACRYLIC_MATERIAL,
            cx,
        );
        let mica = self.material_choice(
            WINDOW_BLUR_MATERIAL_MICA_ID,
            keys::window_appearance::WINDOW_BLUR_MATERIAL_MICA,
            mica,
            MICA_MATERIAL,
            cx,
        );
        let action = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(acrylic)
            .child(mica);
        settings_row(SettingsRowSpec {
            id: WINDOW_BLUR_MATERIAL_ROW_ID,
            title: self.text(cx, keys::window_appearance::WINDOW_BLUR_MATERIAL),
            description: Some(self.text(cx, keys::window_appearance::WINDOW_BLUR_MATERIAL_DESC)),
            icon: None,
            action: Some(action.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    fn material_choice(
        &self,
        id: &'static str,
        label_key: TranslationKey,
        active: bool,
        material: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = self.text(cx, label_key);
        let entity = cx.entity().downgrade();
        button(
            id,
            label.clone(),
            choice_variant(active),
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .aria_label(label)
        .aria_selected(active)
        .on_click(move |_, _, app| {
            let _ = entity.update(app, |this, cx| this.set_window_blur_material(material, cx));
        })
        .test_support()
    }

    /// The macOS blur radius slider.
    fn radius_row(
        &self,
        values: &WindowAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let radius = i32::from(values.window_blur_radius);
        let entity = cx.entity().downgrade();
        let control = slider(
            SliderSpec {
                id: WINDOW_BLUR_RADIUS_SLIDER_ID,
                label: self.text(cx, keys::window_appearance::WINDOW_BLUR_RADIUS),
                min: i32::from(*WINDOW_BLUR_RADIUS_RANGE.start()),
                max: i32::from(*WINDOW_BLUR_RADIUS_RANGE.end()),
                step: 1,
                value: radius,
                disabled: false,
                value_text: radius.to_string(),
                theme: self.theme,
                typography,
            },
            move |next: i32, _window: &mut Window, app: &mut App| {
                let _ = entity.update(app, |this, cx| this.set_window_blur_radius(next, cx));
            },
        );
        settings_row(SettingsRowSpec {
            id: WINDOW_BLUR_RADIUS_ROW_ID,
            title: self.text(cx, keys::window_appearance::WINDOW_BLUR_RADIUS),
            description: Some(self.text(cx, keys::window_appearance::WINDOW_BLUR_RADIUS_DESC)),
            icon: None,
            action: Some(div().w(px(SLIDER_WIDTH)).child(control).into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// Whether views paint their own backgrounds at the saved opacity, so
    /// full-screen TUI apps show the blur through their backgrounds.
    fn blur_cells_row(
        &self,
        values: &WindowAppearanceValues,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let typography = self.typography(cx);
        let label = self.text(cx, keys::window_appearance::WINDOW_BLUR_CELLS);
        let entity = cx.entity().downgrade();
        let control = switch(
            WINDOW_BLUR_CELLS_SWITCH_ID,
            SwitchState {
                checked: values.window_blur_cells,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.set_window_blur_cells(next, cx));
            },
        )
        .flex_shrink_0()
        .debug_selector(|| WINDOW_BLUR_CELLS_SWITCH_ID.to_string())
        .accessibility_label(label.clone());
        settings_row(SettingsRowSpec {
            id: WINDOW_BLUR_CELLS_ROW_ID,
            title: label,
            description: Some(self.text(cx, keys::window_appearance::WINDOW_BLUR_CELLS_DESC)),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The opacity of the theme tint over the blur.
    fn opacity_row(
        &self,
        values: &WindowAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let opacity = i32::from(values.window_opacity_percent);
        let entity = cx.entity().downgrade();
        let control = slider(
            SliderSpec {
                id: WINDOW_OPACITY_SLIDER_ID,
                label: self.text(cx, keys::window_appearance::WINDOW_OPACITY),
                min: i32::from(*WINDOW_OPACITY_PERCENT_RANGE.start()),
                max: i32::from(*WINDOW_OPACITY_PERCENT_RANGE.end()),
                step: 5,
                value: opacity,
                disabled: false,
                value_text: format!("{opacity}%"),
                theme: self.theme,
                typography,
            },
            move |next: i32, _window: &mut Window, app: &mut App| {
                let _ = entity.update(app, |this, cx| this.set_window_opacity(next, cx));
            },
        );
        settings_row(SettingsRowSpec {
            id: WINDOW_OPACITY_ROW_ID,
            title: self.text(cx, keys::window_appearance::WINDOW_OPACITY),
            description: Some(self.text(cx, keys::window_appearance::WINDOW_OPACITY_DESC)),
            icon: None,
            action: Some(div().w(px(SLIDER_WIDTH)).child(control).into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }
}

/// The variant of a two-choice button: filled when it is the saved choice.
fn choice_variant(active: bool) -> Variant {
    if active {
        Variant::Default
    } else {
        Variant::Outline
    }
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
