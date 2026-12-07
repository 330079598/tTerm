//! Rendering for the theme presets, the follow-system switch and the library.
//!
//! The preset list is the reference page's compact `ThemeCard`: one full-width
//! row per built-in theme with its background swatch, its name, a tone badge,
//! its description and a miniature of the terminal palette. The saved theme is
//! tinted rather than outlined and ends in a check, so the row itself is the
//! mark and there is nothing to edge it.

use gpui_kit::{AnyElement, Div, FontWeight, Hsla, Role, Stateful, div, px, transparent_black};
use tterm_core::i18n::keys;
use tterm_core::theme::definitions;
use tterm_terminal::palette::Rgba as PaletteColor;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{CHECK, LIBRARY, PALETTE, icon};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::library::LIBRARY_OPEN_ID;
use super::*;

/// The theme row's background swatch (`size-5`).
const SWATCH_SIZE: f32 = 20.0;
/// The compact preview's dots and background square.
const DOT_SIZE: f32 = 10.0;
const PREVIEW_BACKGROUND: f32 = 16.0;
const PREVIEW_GAP: f32 = 4.0;
const PREVIEW_ROW_GAP: f32 = 3.0;
/// React's `border-white/10` on every preview mark.
const PREVIEW_BORDER: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.1,
};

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
            children.push(self.presets(typography, cx).into_any_element());
            children.push(self.library_entry(cx).into_any_element());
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
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    /// Follows the system appearance, choosing a light and a dark theme.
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
            move |next, _, window, app| {
                let _ = entity.update(app, |this, cx| this.set_follow_system(next, window, cx));
            },
        )
        .track_focus(&self.follow_focus)
        .flex_shrink_0()
        .debug_selector(|| FOLLOW_SWITCH_ID.to_string())
        .accessibility_label(switch_label);
        settings_row(SettingsRowSpec {
            id: FOLLOW_ROW_ID,
            title: label,
            description: Some(self.text(cx, keys::THEME_FOLLOW_SYSTEM_DESC)),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    fn library_entry(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::THEME_GALLERY_OPEN);
        // The icon goes before the label, so the button text is added as a
        // child after the glyph rather than through the label argument.
        button(
            LIBRARY_OPEN_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| LIBRARY_OPEN_ID.to_string())
        .aria_label(label.clone())
        .child(icon(LIBRARY, hsla(self.theme.colors.foreground, 1.0), 16.0))
        .child(label)
        .on_click(cx.listener(|this, _, window, cx| this.open_library(window, cx)))
    }

    fn presets(&self, typography: UiTypography, cx: &mut Context<Self>) -> Div {
        let mut area = div().flex().flex_col().gap(px(16.0));
        if self.draft.follow_system {
            area = area
                .child(self.group(
                    keys::THEME_LIGHT_APPEARANCE,
                    ThemeSlot::Light,
                    false,
                    typography,
                    cx,
                ))
                .child(self.group(
                    keys::THEME_DARK_APPEARANCE,
                    ThemeSlot::Dark,
                    true,
                    typography,
                    cx,
                ));
        } else {
            let heading = self.text(cx, keys::window_appearance::THEME_PRESETS);
            area = area
                .child(section_label(self.theme, typography, heading))
                .child(self.list(ThemeSlot::Single, None, typography, cx));
        }
        area
    }

    fn group(
        &self,
        label_key: TranslationKey,
        slot: ThemeSlot,
        dark: bool,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.text(cx, label_key);
        let (id, selector_id) = match slot {
            ThemeSlot::Light => (LIGHT_GROUP_ID, LIGHT_GROUP_ID),
            _ => (DARK_GROUP_ID, DARK_GROUP_ID),
        };
        div()
            .id(id)
            .debug_selector(move || selector_id.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label(self.theme, typography, label))
            .child(self.list(slot, Some(dark), typography, cx))
    }

    fn list(
        &self,
        slot: ThemeSlot,
        tone: Option<bool>,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().gap(px(6.0));
        for id in PRESETS
            .into_iter()
            .filter(|id| tone.is_none_or(|dark| is_dark(id) == dark))
        {
            list = list.child(self.card(slot, id, typography, cx));
        }
        list
    }

    /// One compact theme row: the swatch, the name with its tone, the
    /// description and the terminal palette miniature.
    fn card(
        &self,
        slot: ThemeSlot,
        id: &'static str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (title_size, title_line) = typography.sm();
        let (body_size, body_line) = typography.xs();
        let selected = self.selected_in(slot) == id;
        let preview =
            crate::app_window::theme::preset_ui_theme(id, self.config.read(cx).custom_themes());
        let name = self.text(cx, name_key(id));
        let description = self.text(cx, description_key(id));
        let (tone_key, tone_variant) = preset_tone(id);
        let tone = self.text(cx, tone_key);
        let option_id = option_id(slot, id);
        let selector_id = option_id.clone();
        let label = name.clone();
        let mut row = card(self.theme)
            .id(option_id)
            .debug_selector(move || selector_id.clone())
            .overflow_hidden()
            .border_color(transparent_black())
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .aria_selected(selected)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_preset(slot, id, window, cx);
            }));
        if selected {
            row = row.bg(hsla(colors.primary, 0.1));
        }
        row.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(12.0))
                .py(px(10.0))
                .child(
                    div()
                        .flex_none()
                        .size(px(SWATCH_SIZE))
                        .rounded_full()
                        .border(px(1.0))
                        .border_color(hsla(colors.border, 1.0))
                        .bg(hsla(preview.colors.background, 1.0)),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_col()
                        .items_start()
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(title_size)
                                        .line_height(title_line)
                                        .font_weight(FontWeight(500.0))
                                        .text_color(hsla(colors.foreground, 1.0))
                                        .child(name),
                                )
                                .child(tone_badge(tone, tone_variant, self.theme, typography)),
                        )
                        .child(
                            div()
                                .mt(px(4.0))
                                .truncate()
                                .text_size(body_size)
                                .line_height(body_line)
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                )
                .child(palette_preview(id))
                .when(selected, |row| {
                    row.child(div().flex_none().ml(px(4.0)).child(icon(
                        CHECK,
                        hsla(colors.primary, 1.0),
                        16.0,
                    )))
                }),
        )
    }
}

/// The badge a preset row shows: the two neutral themes are recommended, the
/// expressive ones are not.
pub(super) fn preset_tone(id: &str) -> (TranslationKey, BadgeVariant) {
    if id == "default" || id == "light" {
        (
            keys::window_appearance::THEME_RECOMMENDED,
            BadgeVariant::Secondary,
        )
    } else {
        (
            keys::window_appearance::THEME_EXPRESSIVE,
            BadgeVariant::Outline,
        )
    }
}

/// The small badge of a theme row (`h-5 px-1.5 text-[10px]` in React).
fn tone_badge(label: String, variant: BadgeVariant, theme: Theme, typography: UiTypography) -> Div {
    badge(label, variant, theme, typography)
        .h(px(20.0))
        .px(px(6.0))
        .py(px(0.0))
        .text_size(typography.px(10.0))
        .line_height(typography.px(13.0))
}

/// A muted heading above a list of theme rows.
fn section_label(theme: Theme, typography: UiTypography, label: String) -> Div {
    let (font_size, line_height) = typography.xs();
    div()
        .text_size(font_size)
        .line_height(line_height)
        .font_weight(FontWeight(500.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(label)
}

/// The miniature of a theme's terminal palette: its background, the text, cursor
/// and selection marks, then the eight ANSI colours and their bright pair.
fn palette_preview(id: &str) -> Div {
    let Some(preset) = definitions::get_preset_theme(id) else {
        return div();
    };
    let palette = preset.terminal.to_terminal_palette();
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(PREVIEW_ROW_GAP))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(PREVIEW_GAP))
                .child(
                    div()
                        .flex_none()
                        .w(px(PREVIEW_BACKGROUND))
                        .h(px(PREVIEW_BACKGROUND))
                        .rounded(px(2.0))
                        .border(px(1.0))
                        .border_color(PREVIEW_BORDER)
                        .bg(palette_hsla(palette.background)),
                )
                .child(dot(palette.foreground))
                .child(dot(palette.cursor))
                .child(dot(palette.selection_background)),
        )
        .child(dot_row([
            palette.black,
            palette.red,
            palette.green,
            palette.yellow,
            palette.blue,
            palette.magenta,
            palette.cyan,
            palette.white,
        ]))
        .child(dot_row([
            palette.bright_black,
            palette.bright_red,
            palette.bright_green,
            palette.bright_yellow,
            palette.bright_blue,
            palette.bright_magenta,
            palette.bright_cyan,
            palette.bright_white,
        ]))
}

fn dot(color: PaletteColor) -> Div {
    div()
        .flex_none()
        .size(px(DOT_SIZE))
        .rounded_full()
        .border(px(1.0))
        .border_color(PREVIEW_BORDER)
        .bg(palette_hsla(color))
}

fn dot_row(colors: [PaletteColor; 8]) -> Div {
    let mut row = div().flex().items_center().gap(px(PREVIEW_GAP));
    for color in colors {
        row = row.child(dot(color));
    }
    row
}

/// The drawing colour of one resolved terminal palette entry.
fn palette_hsla(color: PaletteColor) -> Hsla {
    Hsla::from(gpui_kit::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: f32::from(color.a) / 255.0,
    })
}

/// The line that shows a failed save below the presets.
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
