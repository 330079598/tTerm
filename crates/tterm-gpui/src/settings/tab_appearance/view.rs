//! Rendering for the Tab Appearance sections: the width mode, the standard
//! width field, the hover tooltip switch, and the stack of Tab icons and AI
//! agent badge groups.
//!
//! Every group is a `SettingsSection` and every row is the shared `SettingsRow`
//! card, so the tab preferences look like the Interface, Window and Split pane
//! groups beside them. The width group opens the Appearance page's tab
//! preferences; the tooltip, icon and badge groups follow it the same way.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{
    CHECK, GALLERY_HORIZONTAL, MESSAGE_SQUARE_TEXT, PANELS_TOP_LEFT, TRIANGLE_ALERT, icon,
};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::switch_row::SwitchRow;
use super::*;

/// The row that holds the width-mode choice, which starts its own group.
const WIDTH_MODE_ROW_ID: &str = "settings-tab-width-mode-row";
/// The row that holds the tab-style choice.
const STYLE_MODE_ROW_ID: &str = "settings-tab-style-mode-row";

/// The width mode choices in the order the reference page shows them.
const WIDTH_MODE_CHOICES: [(&str, &str, TranslationKey); 2] = [
    (
        "adaptive",
        WIDTH_ADAPTIVE_ID,
        keys::tab_appearance::TAB_WIDTH_ADAPTIVE,
    ),
    (
        STANDARD_WIDTH_MODE,
        WIDTH_STANDARD_ID,
        keys::tab_appearance::TAB_WIDTH_STANDARD,
    ),
];

/// The tab card style choices shown in the Tab style group.
const STYLE_CHOICES: [(&str, &str, TranslationKey); 2] = [
    (
        "cards",
        STYLE_CARDS_ID,
        keys::tab_appearance::TAB_STYLE_CARDS,
    ),
    (
        FLOATING_TAB_STYLE,
        STYLE_FLOATING_ID,
        keys::tab_appearance::TAB_STYLE_FLOATING,
    ),
];

/// The field width in logical pixels, wide enough for three digits and their
/// spinner in the reference layout.
const WIDTH_INPUT: f32 = 96.0;

/// One button of a two-option segmented choice row.
struct SegmentOption {
    id: &'static str,
    label: String,
    active: bool,
    value: &'static str,
    setter: fn(&mut TabAppearanceSetting, &'static str, &mut Context<TabAppearanceSetting>),
}

impl TabAppearanceSetting {
    /// Renders every Tab preference as one stack of four groups.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        self.sync_shell_picker(&values, cx);
        self.sync_agent_colors(&values, cx);
        let typography = self.typography(cx);
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(24.0));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, typography, &error));
        }
        section
            .child(self.width_section(&values, cx))
            .child(self.style_section(&values, cx))
            .child(self.tooltip_section(&values, cx))
            .child(self.icons_section(&values, cx))
            .child(self.agent_section(&values, cx))
            .child(self.toolbar_buttons_section(&values, cx))
    }

    fn width_section(
        &self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let mut rows = vec![
            self.width_mode_row(values, typography, cx)
                .into_any_element(),
        ];
        if values.width_mode == STANDARD_WIDTH_MODE {
            rows.push(self.standard_width_row(typography, cx).into_any_element());
        }
        settings_section(
            SettingsSectionSpec {
                id: WIDTH_SECTION_ID,
                icon: Some(GALLERY_HORIZONTAL),
                title: self.text(cx, keys::tab_appearance::TAB_WIDTH),
                description: Some(self.text(cx, keys::tab_appearance::TAB_WIDTH_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    /// The hover tooltip group: whether a tab shows its full title and
    /// connection while the pointer rests on it.
    fn tooltip_section(
        &self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let row = self.switch_row(
            SwitchRow {
                row_id: TOOLTIP_ROW_ID,
                switch_id: TOOLTIP_SWITCH_ID,
                title: self.text(cx, keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW),
                description: self.text(cx, keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW_DESC),
                checked: values.hover_tooltip,
                focus: self.tooltip_show_focus.clone(),
                setter: TabAppearanceSetting::set_hover_tooltip,
            },
            typography,
            cx,
        );
        settings_section(
            SettingsSectionSpec {
                id: TOOLTIP_SECTION_ID,
                icon: Some(MESSAGE_SQUARE_TEXT),
                title: self.text(cx, keys::tab_appearance::TAB_HOVER_TOOLTIP),
                description: Some(self.text(cx, keys::tab_appearance::TAB_HOVER_TOOLTIP_DESC)),
                theme: self.theme,
                typography,
            },
            vec![row.into_any_element()],
        )
        .test_support()
    }

    /// The tab style group: whether inactive tabs show separate cards or blend
    /// into the title bar, and whether the active tab draws the top bar.
    fn style_section(
        &self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let style_row = self.tab_style_row(values, typography, cx);
        let indicator_row = self.switch_row(
            SwitchRow {
                row_id: ACTIVE_INDICATOR_ROW_ID,
                switch_id: ACTIVE_INDICATOR_SWITCH_ID,
                title: self.text(cx, keys::tab_appearance::TAB_ACTIVE_INDICATOR_SHOW),
                description: self.text(cx, keys::tab_appearance::TAB_ACTIVE_INDICATOR_SHOW_DESC),
                checked: values.active_indicator,
                focus: self.active_indicator_show_focus.clone(),
                setter: TabAppearanceSetting::set_active_indicator,
            },
            typography,
            cx,
        );
        settings_section(
            SettingsSectionSpec {
                id: STYLE_SECTION_ID,
                icon: Some(PANELS_TOP_LEFT),
                title: self.text(cx, keys::tab_appearance::TAB_STYLE),
                description: Some(self.text(cx, keys::tab_appearance::TAB_STYLE_DESC)),
                theme: self.theme,
                typography,
            },
            vec![
                style_row.into_any_element(),
                indicator_row.into_any_element(),
            ],
        )
        .test_support()
    }

    fn tab_style_row(
        &self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = if values.tab_style == FLOATING_TAB_STYLE {
            FLOATING_TAB_STYLE
        } else {
            "cards"
        };
        let options = STYLE_CHOICES
            .into_iter()
            .map(|(value, id, key)| SegmentOption {
                id,
                label: self.text(cx, key),
                active: current == value,
                value,
                setter: TabAppearanceSetting::set_tab_style,
            })
            .collect::<Vec<_>>();
        let mut segments = div().flex().gap(px(8.0)).track_focus(&self.tab_style_focus);
        for option in options {
            segments = segments.child(self.segment(option, typography, cx));
        }
        settings_row(SettingsRowSpec {
            id: STYLE_MODE_ROW_ID,
            title: self.text(cx, keys::tab_appearance::TAB_STYLE_MODE),
            description: Some(self.text(cx, keys::tab_appearance::TAB_STYLE_MODE_DESC)),
            icon: None,
            action: None,
            body: Some(segments.into_any_element()),
            theme: self.theme,
            typography,
        })
    }

    fn width_mode_row(
        &self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let options = WIDTH_MODE_CHOICES
            .into_iter()
            .map(|(value, id, key)| SegmentOption {
                id,
                label: self.text(cx, key),
                active: values.width_mode == value,
                value,
                setter: TabAppearanceSetting::set_width_mode,
            })
            .collect::<Vec<_>>();
        let mut segments = div()
            .flex()
            .gap(px(8.0))
            .track_focus(&self.width_mode_focus);
        for option in options {
            segments = segments.child(self.segment(option, typography, cx));
        }
        settings_row(SettingsRowSpec {
            id: WIDTH_MODE_ROW_ID,
            title: self.text(cx, keys::tab_appearance::TAB_WIDTH_MODE),
            description: Some(self.text(cx, keys::tab_appearance::TAB_WIDTH_MODE_DESC)),
            icon: None,
            action: None,
            body: Some(segments.into_any_element()),
            theme: self.theme,
            typography,
        })
    }

    fn segment(
        &self,
        option: SegmentOption,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (font_size, line_height) = typography.xs();
        let SegmentOption {
            id,
            label,
            active,
            value,
            setter,
        } = option;
        let text = label.clone();
        let mut segment = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .min_w_0()
            .px(px(12.0))
            .py(px(6.0))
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
            .cursor_pointer()
            .role(Role::Button)
            .aria_selected(active)
            .aria_label(label)
            .on_click(cx.listener(move |this, _, _, cx| setter(this, value, cx)))
            .child(
                div()
                    .truncate()
                    .text_size(font_size)
                    .line_height(line_height)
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
                    .child(text),
            );
        if active {
            segment = segment.child(div().flex_shrink_0().child(icon(
                CHECK,
                hsla(colors.primary, 1.0),
                14.0,
            )));
        } else {
            segment = segment.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        segment.test_support()
    }

    /// The standard width row: its accepted range, the field and the pixel
    /// unit.
    fn standard_width_row(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (font_size, line_height) = typography.xs();
        let field = self.width_input.as_ref().map(|state| {
            input(
                state,
                InputOptions {
                    disabled: self.saving,
                    theme: Some(self.theme),
                    size: gpui_kit::component::Size::Small,
                    height: 32.0,
                    ..InputOptions::default()
                },
            )
            .id(STANDARD_WIDTH_INPUT_ID)
            .debug_selector(|| STANDARD_WIDTH_INPUT_ID.to_string())
            .w(px(WIDTH_INPUT))
            .test_support()
        });
        let action = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(field)
            .child(
                div()
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child("px"),
            );
        settings_row(SettingsRowSpec {
            id: STANDARD_WIDTH_ROW_ID,
            title: self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH),
            description: Some(self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH_RANGE)),
            icon: None,
            action: Some(action.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }
}

/// The banner that shows a failed write above the groups.
fn error_banner(theme: Theme, typography: UiTypography, message: &str) -> impl IntoElement + use<> {
    let colors = theme.colors;
    let (font_size, line_height) = typography.xs();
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
                .text_size(font_size)
                .line_height(line_height)
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
        .test_support()
}
