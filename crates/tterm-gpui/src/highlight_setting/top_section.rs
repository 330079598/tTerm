//! The page's first settings section: the enable switches and the default set.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, FocusHandle, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{HIGHLIGHTER, LIST_CHECKS, MONITOR, POWER, TRIANGLE_ALERT, icon};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::toolbar::SetSelector;
use super::{
    HIGHLIGHT_ALT_SCREEN_SWITCH_ID, HIGHLIGHT_DEFAULT_SET_SELECT_ID, HIGHLIGHT_ENABLED_SWITCH_ID,
    HIGHLIGHT_ERROR_ID, HIGHLIGHT_TOP_SECTION_ID, HighlightSetting,
};

impl HighlightSetting {
    /// The page's first settings section: the switches and the default set.
    pub(super) fn top_section(
        &mut self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let config = self.highlight(cx);
        let sets = self.sets(cx);
        let labels: Vec<(String, String)> = sets
            .iter()
            .map(|set| (set.id.clone(), self.set_name(set, cx)))
            .collect();
        let enabled_label = self.text(cx, keys::highlight::ENABLED);
        let alternate_label = self.text(cx, keys::highlight::ALTERNATE_SCREEN);
        let enabled_switch = self.toggle_switch(
            HIGHLIGHT_ENABLED_SWITCH_ID,
            config.enabled,
            enabled_label.clone(),
            self.enabled_focus.clone(),
            cx,
            Self::toggle_enabled,
        );
        let alternate_switch = self.toggle_switch(
            HIGHLIGHT_ALT_SCREEN_SWITCH_ID,
            config.alternate_screen,
            alternate_label.clone(),
            self.alternate_screen_focus.clone(),
            cx,
            Self::toggle_alternate_screen,
        );
        let selector = self.set_selector(
            HIGHLIGHT_DEFAULT_SET_SELECT_ID,
            labels,
            config.default_set.clone(),
            self.default_set_focus.clone(),
            SetSelector::Default,
            cx,
        );
        let rows = vec![
            self.switch_row(
                "settings-highlight-enabled-row",
                POWER,
                self.text(cx, keys::highlight::ENABLED),
                self.text(cx, keys::highlight::ENABLED_DESC),
                enabled_switch,
                typography,
            ),
            settings_row(SettingsRowSpec {
                id: "settings-highlight-default-set-row",
                title: self.text(cx, keys::highlight::DEFAULT_SET),
                description: Some(self.text(cx, keys::highlight::DEFAULT_SET_DESC)),
                icon: Some(LIST_CHECKS),
                action: Some(selector.into_any_element()),
                body: None,
                theme: self.theme,
                typography,
            })
            .into_any_element(),
            self.switch_row(
                "settings-highlight-alt-screen-row",
                MONITOR,
                self.text(cx, keys::highlight::ALTERNATE_SCREEN),
                self.text(cx, keys::highlight::ALTERNATE_SCREEN_DESC),
                alternate_switch,
                typography,
            ),
        ];
        let focus = self.header_focus.clone();
        settings_section(
            SettingsSectionSpec {
                id: HIGHLIGHT_TOP_SECTION_ID,
                icon: Some(HIGHLIGHTER),
                title: self.text(cx, keys::highlight::TITLE),
                description: Some(self.text(cx, keys::highlight::DESCRIPTION)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .track_focus(&focus)
        .test_support()
    }

    /// One settings row whose control is a switch.
    fn switch_row(
        &self,
        id: &'static str,
        glyph: &'static [u8],
        title: String,
        description: String,
        control: impl IntoElement,
        typography: UiTypography,
    ) -> gpui_kit::AnyElement {
        settings_row(SettingsRowSpec {
            id,
            title,
            description: Some(description),
            icon: Some(glyph),
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
        .into_any_element()
    }

    /// A switch that runs `apply` with the next value.
    fn toggle_switch(
        &self,
        id: &'static str,
        checked: bool,
        label: String,
        focus: FocusHandle,
        cx: &mut Context<Self>,
        apply: fn(&mut Self, bool, &mut Context<Self>),
    ) -> impl IntoElement + use<> {
        let entity = cx.entity().downgrade();
        switch(
            id,
            SwitchState {
                checked,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| apply(this, next, cx));
            },
        )
        .track_focus(&focus)
        .debug_selector(move || id.to_string())
        .accessibility_label(label)
        .flex_shrink_0()
    }

    /// A red banner above the sections that shows a failed write.
    pub(super) fn error_banner(
        &self,
        typography: UiTypography,
        message: &str,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (font_size, line_height) = typography.xs();
        div()
            .id(HIGHLIGHT_ERROR_ID)
            .debug_selector(|| HIGHLIGHT_ERROR_ID.to_string())
            .role(Role::Alert)
            .aria_label(message.to_string())
            .flex()
            .items_start()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.destructive, 1.0))
            .bg(hsla(colors.destructive, 0.08))
            .px(px(10.0))
            .py(px(8.0))
            .child(div().flex_shrink_0().child(icon(
                TRIANGLE_ALERT,
                hsla(colors.destructive, 1.0),
                14.0,
            )))
            .child(
                div()
                    .whitespace_normal()
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(message.to_string()),
            )
            .test_support()
    }
}
