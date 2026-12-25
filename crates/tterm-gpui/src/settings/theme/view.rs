//! Rendering for the theme section: the follow-system row, the cards, the
//! action bar and the library panel.
//!
//! The preset list is the reference page's compact `ThemeCard` grid. While
//! Following is on, the row above the list names one theme for each system
//! appearance, and every card writes the slot that matches its own tone.

use gpui_kit::{AnyElement, App, Context, Div, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{MOON, PALETTE, SUN};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

impl ThemeSetting {
    /// Renders the section into the Appearance page.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let typography = self.typography(cx);
        let title = self.text(cx, keys::THEME_TITLE);
        let description = self.text(cx, keys::THEME_DESCRIPTION);
        let mut children = vec![self.follow_row(typography, cx).into_any_element()];
        if self.library.open {
            children.push(self.library_panel(cx).into_any_element());
        } else {
            children.push(self.preset_section(typography, cx).into_any_element());
            children.push(self.library_cards(typography, cx).into_any_element());
            children.push(self.custom_section(typography, cx).into_any_element());
            children.push(self.action_bar(cx).into_any_element());
            if let Some(error) = self.error.clone() {
                children.push(error_line(self.theme, typography, &error));
            }
        }
        settings_section(
            SettingsSectionSpec {
                id: SECTION_ID,
                icon: Some(PALETTE),
                title,
                description: Some(description),
                theme: self.theme,
                typography,
            },
            children,
        )
        .track_focus(&self.focus)
        .capture_key_down(cx.listener(Self::handle_key))
    }

    /// The interface scale the section follows, from the saved configuration.
    pub(super) fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// Follows the system appearance, choosing a theme for each slot.
    fn follow_row(&self, typography: UiTypography, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::THEME_FOLLOW_SYSTEM);
        let entity = cx.entity().downgrade();
        let switch_label = label.clone();
        let control = switch(
            FOLLOW_SWITCH_ID,
            SwitchState {
                checked: self.draft.follow_system,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.set_follow_system(next, cx));
            },
        )
        .track_focus(&self.follow_focus)
        .flex_shrink_0()
        .debug_selector(|| FOLLOW_SWITCH_ID.to_string())
        .accessibility_label(switch_label);
        let body = self.draft.follow_system.then(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .id(LIGHT_GROUP_ID)
                        .debug_selector(|| LIGHT_GROUP_ID.to_string())
                        .w_full()
                        .child(self.slot_select_row(
                            ThemeSlot::Light,
                            SUN,
                            keys::THEME_LIGHT_APPEARANCE,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id(DARK_GROUP_ID)
                        .debug_selector(|| DARK_GROUP_ID.to_string())
                        .w_full()
                        .child(self.slot_select_row(
                            ThemeSlot::Dark,
                            MOON,
                            keys::THEME_DARK_APPEARANCE,
                            cx,
                        )),
                )
                .into_any_element()
        });
        settings_row(SettingsRowSpec {
            id: FOLLOW_ROW_ID,
            title: label,
            description: Some(self.text(cx, keys::THEME_FOLLOW_SYSTEM_DESC)),
            icon: None,
            action: Some(control.into_any_element()),
            body,
            theme: self.theme,
            typography,
        })
    }
}

/// The line that shows a failed save below the cards.
fn error_line(theme: Theme, typography: UiTypography, message: &str) -> AnyElement {
    let (font_size, line_height) = typography.xs();
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
        .whitespace_normal()
        .text_size(font_size)
        .line_height(line_height)
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(message.to_string())
        .into_any_element()
}
