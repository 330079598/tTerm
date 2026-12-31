//! The theme cards on the Appearance page.
//!
//! Each row is the reference page's compact `ThemeCard`: the theme's own
//! background swatch, its name, a tone badge where it has one, its one-line
//! description, a miniature of its terminal palette and a check when it is
//! the theme in use. The actions sit beside the row rather than inside it, so
//! pressing Edit never also chooses the theme.
//!
//! There are three groups: the presets, with their override-aware names and
//! Restore action; the starred library themes; and the user's custom themes.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, Role, Stateful, Window, div, px, transparent_black,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::theme::catalog::load_theme_catalog;
use tterm_core::theme::types::{CatalogTheme, CustomTheme, PRESET_THEME_IDS};
use tterm_terminal::theme::PaletteText;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{
    CHECK, CHEVRON_DOWN, CHEVRON_UP, COPY, DOWNLOAD, LIBRARY, PENCIL, PLUS, ROTATE_CCW, STAR,
    TRASH_2, icon,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::library::{LIBRARY_OPEN_ID, row_id};
use super::palette_preview::{hsl_color, theme_preview_swatches};
use super::{ThemeSetting, ThemeSlot, description_key, name_key, option_id};

/// The preset group, its expand toggle, the library group and the custom
/// group.
pub(crate) const PRESET_SECTION_ID: &str = "settings-theme-presets";
pub(crate) const PRESETS_TOGGLE_ID: &str = "settings-theme-presets-toggle";
pub(crate) const LIBRARY_CARDS_ID: &str = "settings-theme-library-cards";
pub(crate) const CUSTOM_SECTION_ID: &str = "settings-theme-custom";
pub(crate) const IMPORT_ID: &str = "settings-theme-import";
pub(crate) const CREATE_ID: &str = "settings-theme-create";
/// Each icon action, followed by the theme id.
pub(crate) const PRESET_EDIT_PREFIX: &str = "settings-theme-preset-edit-";
pub(crate) const PRESET_DUPLICATE_PREFIX: &str = "settings-theme-preset-duplicate-";
pub(crate) const PRESET_RESTORE_PREFIX: &str = "settings-theme-preset-restore-";
pub(crate) const CUSTOM_EDIT_PREFIX: &str = "settings-theme-custom-edit-";
pub(crate) const CUSTOM_DUPLICATE_PREFIX: &str = "settings-theme-custom-duplicate-";
pub(crate) const CUSTOM_DELETE_PREFIX: &str = "settings-theme-custom-delete-";
pub(crate) const LIBRARY_STAR_PREFIX: &str = "settings-theme-library-star-";
pub(crate) const LIBRARY_COPY_PREFIX: &str = "settings-theme-library-copy-";

/// The background swatch on a card (`size-5`).
const SWATCH_SIZE: f32 = 20.0;
/// The icon inside a compact action button.
const ACTION_ICON: f32 = 14.0;
/// Lucide's yellow-500, the fill a starred theme uses.
const STAR_COLOR: Hsl = Hsl::new(48.0, 96.0, 53.0);

/// Everything a card paints beside its actions.
pub(super) struct ThemeCardSpec {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) tone: Option<(String, BadgeVariant)>,
    pub(super) palette: PaletteText,
    pub(super) background: Hsl,
    pub(super) selected: bool,
}

/// What choosing a card writes.
#[derive(Clone)]
enum CardSelect {
    /// One built-in slot and the preset it saves.
    Slot(ThemeSlot, &'static str),
    /// The slot the theme's own tone selects.
    ThemeId(String),
}

impl ThemeSetting {
    /// The preset list and its expand toggle.
    pub(super) fn preset_section(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let heading = self.text(cx, keys::window_appearance::THEME_PRESETS);
        let mut list = div().flex().flex_col().gap(px(6.0));
        for id in self.visible_presets(cx) {
            list = list.child(self.preset_card(id, typography, cx));
        }
        div()
            .id(PRESET_SECTION_ID)
            .debug_selector(|| PRESET_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label(self.theme, typography, heading))
            .child(list)
            .child(self.preset_toggle(typography, cx))
    }

    /// The presets the list shows: all of them, or the two neutral themes and
    /// whichever preset is in use.
    pub(super) fn visible_presets(&self, cx: &App) -> Vec<&'static str> {
        if self.show_all_presets {
            return PRESET_THEME_IDS.to_vec();
        }
        let current = self.current_theme_id(cx);
        PRESET_THEME_IDS
            .iter()
            .copied()
            .filter(|id| *id == "default" || *id == "light" || *id == current)
            .collect()
    }

    /// "Show N more themes" / "Show fewer themes", or nothing when every
    /// preset already fits in the compact list.
    fn preset_toggle(&self, typography: UiTypography, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.compact_presets(cx);
        let hidden = PRESET_THEME_IDS.len().saturating_sub(compact);
        if hidden == 0 {
            return div().into_any_element();
        }
        let label = if self.show_all_presets {
            self.text(cx, keys::theme_editor::THEME_EDITOR_SHOW_FEWER_PRESETS)
        } else {
            self.translated(
                cx,
                TranslationRequest::new(keys::theme_editor::THEME_EDITOR_SHOW_MORE_PRESETS)
                    .count(hidden as f64),
            )
        };
        let theme = self.theme;
        let chevron = if self.show_all_presets {
            CHEVRON_UP
        } else {
            CHEVRON_DOWN
        };
        button(
            PRESETS_TOGGLE_ID,
            "",
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| PRESETS_TOGGLE_ID.to_string())
        .w_full()
        .mt(px(6.0))
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_expanded(self.show_all_presets)
        .action_icon(
            chevron,
            hsla(theme.colors.muted_foreground, 1.0),
            ACTION_ICON,
        )
        .child(
            div()
                .text_size(typography.px(13.0))
                .line_height(typography.px(17.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(label),
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_presets(cx)))
        .into_any_element()
    }

    /// The presets the compact list keeps: the neutrals and the one in use.
    fn compact_presets(&self, cx: &App) -> usize {
        let current = self.current_theme_id(cx);
        PRESET_THEME_IDS
            .iter()
            .filter(|id| **id == "default" || **id == "light" || **id == current)
            .count()
    }

    /// One preset card, with the override's own name, description and colours
    /// and its Restore action.
    fn preset_card(
        &self,
        id: &'static str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let spec = self.preset_spec(id, cx);
        let has_override = self
            .config
            .read(cx)
            .preset_overrides()
            .iter()
            .any(|theme| theme.id == id);
        let mut actions = vec![
            self.action_button(
                format!("{PRESET_EDIT_PREFIX}{id}"),
                PENCIL,
                self.text(cx, keys::theme_editor::THEME_EDITOR_EDIT),
                self.theme.colors.foreground,
                cx,
                move |this, window, cx| this.request_editor_for(id.to_string(), window, cx),
            )
            .into_any_element(),
            self.action_button(
                format!("{PRESET_DUPLICATE_PREFIX}{id}"),
                COPY,
                self.text(cx, keys::theme_editor::THEME_EDITOR_DUPLICATE),
                self.theme.colors.foreground,
                cx,
                move |this, window, cx| {
                    this.open_duplicate_dialog(id.to_string(), false, window, cx);
                },
            )
            .into_any_element(),
        ];
        if has_override {
            actions.push(
                self.action_button(
                    format!("{PRESET_RESTORE_PREFIX}{id}"),
                    ROTATE_CCW,
                    self.text(cx, keys::theme_editor::THEME_EDITOR_RESTORE_PRESET),
                    self.theme.colors.foreground,
                    cx,
                    move |this, _, cx| this.reset_preset(id.to_string(), cx),
                )
                .into_any_element(),
            );
        }
        self.theme_card(
            cx,
            spec,
            CardSelect::Slot(self.auto_slot(id, cx), id),
            typography,
            actions,
        )
    }

    /// The parts of a preset card that depend on the saved override.
    fn preset_spec(&self, id: &'static str, cx: &App) -> ThemeCardSpec {
        let config = self.config.read(cx);
        let overrides = config.preset_overrides();
        let override_theme = overrides.iter().find(|theme| theme.id == id);
        let name =
            override_theme.map_or_else(|| self.text(cx, name_key(id)), |theme| theme.name.clone());
        let description = match override_theme {
            Some(theme) => theme
                .description
                .as_str()
                .filter(|text| !text.is_empty())
                .map_or_else(
                    || self.text(cx, keys::theme_editor::THEME_EDITOR_NO_DESCRIPTION),
                    str::to_string,
                ),
            None => self.text(cx, description_key(id)),
        };
        let palette = resolved_palette(id, config.custom_themes());
        let background = super::preset_ui_theme(id, config.custom_themes())
            .colors
            .background;
        let (tone_key, variant) = preset_tone(id);
        ThemeCardSpec {
            id: option_id(self.auto_slot(id, cx), id),
            name,
            description,
            tone: Some((self.text(cx, tone_key), variant)),
            palette,
            background,
            selected: self.current_theme_id(cx) == id,
        }
    }

    /// The library themes: the starred ones, then the theme in use when it is
    /// a library theme that is not starred yet.
    pub(super) fn library_cards(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let themes = self.library_card_themes(cx);
        if themes.is_empty() {
            return div().into_any_element();
        }
        let heading = self.text(cx, keys::theme_editor::THEME_GALLERY_LIBRARY_THEMES);
        let current = self.current_theme_id(cx);
        let mut list = div().flex().flex_col().gap(px(6.0));
        for theme in themes {
            list = list.child(self.library_card(theme, &current, typography, cx));
        }
        div()
            .id(LIBRARY_CARDS_ID)
            .debug_selector(|| LIBRARY_CARDS_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label(self.theme, typography, heading))
            .child(list)
            .into_any_element()
    }

    /// The library themes the section lists, in display order.
    fn library_card_themes(&self, cx: &App) -> Vec<&'static CatalogTheme> {
        let config = self.config.read(cx);
        let favorites = &config.config().favorite_themes;
        let current = self.current_theme_id(cx);
        let Ok(catalog) = load_theme_catalog() else {
            return Vec::new();
        };
        let mut ids: Vec<String> = Vec::new();
        if !favorites.contains(&current) {
            ids.push(current);
        }
        for id in favorites {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        ids.iter()
            .filter_map(|id| catalog.iter().find(|theme| &theme.id == id))
            .collect()
    }

    /// One starred library row, with its star and copy actions.
    fn library_card(
        &self,
        theme: &'static CatalogTheme,
        current: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let favorite = self
            .config
            .read(cx)
            .config()
            .favorite_themes
            .iter()
            .any(|id| id == &theme.id);
        let tone = if theme.is_dark() {
            self.text(cx, keys::theme_editor::THEME_GALLERY_DARK)
        } else {
            self.text(cx, keys::theme_editor::THEME_GALLERY_LIGHT)
        };
        let star_label = self.text(
            cx,
            if favorite {
                keys::theme_editor::THEME_GALLERY_UNFAVORITE
            } else {
                keys::theme_editor::THEME_GALLERY_FAVORITE
            },
        );
        let copy_label = self.text(cx, keys::theme_editor::THEME_GALLERY_COPY);
        let id = theme.id.clone();
        let star_id = format!("{LIBRARY_STAR_PREFIX}{id}");
        let copy_id = format!("{LIBRARY_COPY_PREFIX}{id}");
        let star_color = if favorite {
            STAR_COLOR
        } else {
            self.theme.colors.foreground
        };
        let star_theme_id = id.clone();
        let copy_theme_id = id.clone();
        let actions = vec![
            self.action_button(
                star_id,
                STAR,
                star_label,
                star_color,
                cx,
                move |this, _, cx| {
                    this.toggle_favorite(star_theme_id.clone(), cx);
                },
            )
            .into_any_element(),
            self.action_button(
                copy_id,
                COPY,
                copy_label,
                self.theme.colors.foreground,
                cx,
                move |this, window, cx| {
                    this.open_duplicate_dialog(copy_theme_id.clone(), true, window, cx);
                },
            )
            .into_any_element(),
        ];
        let spec = ThemeCardSpec {
            id: row_id(&theme.id),
            name: theme.name.clone(),
            description: tone,
            tone: None,
            palette: theme.terminal().clone(),
            background: hsl_color(&theme.colors().background),
            selected: theme.id == current,
        };
        self.theme_card(cx, spec, CardSelect::ThemeId(id), typography, actions)
    }

    /// The user's own themes, with Edit, Duplicate and Delete.
    pub(super) fn custom_section(
        &self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let themes = self.config.read(cx).standalone_custom_themes();
        if themes.is_empty() {
            return div().into_any_element();
        }
        let heading = self.text(cx, keys::theme_editor::THEME_EDITOR_CUSTOM_THEMES);
        let current = self.current_theme_id(cx);
        let mut list = div().flex().flex_col().gap(px(6.0));
        for theme in &themes {
            list = list.child(self.custom_card(theme, &current, typography, cx));
        }
        div()
            .id(CUSTOM_SECTION_ID)
            .debug_selector(|| CUSTOM_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(section_label(self.theme, typography, heading))
            .child(list)
            .into_any_element()
    }

    fn custom_card(
        &self,
        theme: &CustomTheme,
        current: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = theme.id.clone();
        let name = theme.name.clone();
        let description = theme
            .description
            .as_str()
            .filter(|text| !text.is_empty())
            .map_or_else(
                || self.text(cx, keys::theme_editor::THEME_EDITOR_NO_DESCRIPTION),
                str::to_string,
            );
        let edit_id = format!("{CUSTOM_EDIT_PREFIX}{id}");
        let duplicate_id = format!("{CUSTOM_DUPLICATE_PREFIX}{id}");
        let delete_id = format!("{CUSTOM_DELETE_PREFIX}{id}");
        let edit_theme = id.clone();
        let duplicate_theme = id.clone();
        let delete_theme = id.clone();
        let destructive = self.theme.colors.destructive;
        let actions = vec![
            self.action_button(
                edit_id,
                PENCIL,
                self.text(cx, keys::theme_editor::THEME_EDITOR_EDIT),
                self.theme.colors.foreground,
                cx,
                move |this, window, cx| this.request_editor_for(edit_theme.clone(), window, cx),
            )
            .into_any_element(),
            self.action_button(
                duplicate_id,
                COPY,
                self.text(cx, keys::theme_editor::THEME_EDITOR_DUPLICATE),
                self.theme.colors.foreground,
                cx,
                move |this, window, cx| {
                    this.open_duplicate_dialog(duplicate_theme.clone(), false, window, cx);
                },
            )
            .into_any_element(),
            self.action_button(
                delete_id,
                TRASH_2,
                self.text(cx, keys::theme_editor::THEME_EDITOR_DELETE),
                destructive,
                cx,
                move |this, _, cx| this.open_delete_dialog(delete_theme.clone(), cx),
            )
            .into_any_element(),
        ];
        let spec = ThemeCardSpec {
            id: format!("settings-theme-custom-{id}"),
            name,
            description,
            tone: None,
            palette: theme.terminal.clone(),
            background: hsl_color(&theme.colors.background),
            selected: theme.id == current,
        };
        self.theme_card(cx, spec, CardSelect::ThemeId(id), typography, actions)
    }

    /// The page's three actions: browse, import and create.
    pub(super) fn action_bar(&self, cx: &mut Context<Self>) -> Div {
        let browse = self.text(cx, keys::theme_editor::THEME_GALLERY_OPEN);
        let import = self.text(cx, keys::theme_editor::THEME_IMPORT_OPEN);
        let create = self.text(cx, keys::theme_editor::THEME_EDITOR_CREATE_NEW);
        let theme = self.theme;
        let colors = theme.colors;
        div()
            .flex()
            .gap(px(8.0))
            .w_full()
            .mt(px(4.0))
            .child(
                button(
                    LIBRARY_OPEN_ID,
                    "",
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled: self.saving,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .flex_1()
                .debug_selector(|| LIBRARY_OPEN_ID.to_string())
                .role(Role::Button)
                .aria_label(browse.clone())
                .action_icon_if(!self.saving, LIBRARY, hsla(colors.foreground, 1.0), 16.0)
                .child(browse)
                .on_click(cx.listener(|this, _, window, cx| this.open_library(window, cx))),
            )
            .child(wide_action(
                theme,
                IMPORT_ID,
                DOWNLOAD,
                import,
                self.saving,
                cx,
                |this, window, cx| this.open_import(window, cx),
            ))
            .child(wide_action(
                theme,
                CREATE_ID,
                PLUS,
                create,
                self.saving,
                cx,
                |this, window, cx| this.request_new_theme(window, cx),
            ))
    }

    /// The shared card: the swatch, the text and preview on a clickable body,
    /// then the actions beside it.
    fn theme_card(
        &self,
        cx: &mut Context<Self>,
        spec: ThemeCardSpec,
        select: CardSelect,
        typography: UiTypography,
        actions: Vec<AnyElement>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let (title_size, title_line) = typography.sm();
        let (body_size, body_line) = typography.xs();
        let selector = spec.id.clone();
        let aria = spec.name.clone();
        let selected = spec.selected;
        let mut body = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(aria)
            .aria_selected(selected)
            .hover(|style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| match &select {
                CardSelect::Slot(slot, id) => this.select_theme(*slot, (*id).to_string(), cx),
                CardSelect::ThemeId(id) => this.select_theme_by_id(id.clone(), cx),
            }))
            .child(
                div()
                    .flex_none()
                    .size(px(SWATCH_SIZE))
                    .rounded_full()
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(hsla(spec.background, 1.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .flex()
                            .min_w(px(0.0))
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(title_size)
                                    .line_height(title_line)
                                    .font_weight(FontWeight(500.0))
                                    .text_color(hsla(colors.foreground, 1.0))
                                    .child(spec.name),
                            )
                            .when_some(spec.tone, |row, (label, variant)| {
                                row.child(tone_badge(label, variant, theme, typography))
                            }),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .truncate()
                            .text_size(body_size)
                            .line_height(body_line)
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(spec.description),
                    ),
            )
            .child(theme_preview_swatches(&spec.palette, true))
            .when(selected, |row| {
                row.child(div().flex_none().ml(px(4.0)).child(icon(
                    CHECK,
                    hsla(colors.primary, 1.0),
                    16.0,
                )))
            });
        if selected {
            body = body.bg(hsla(colors.primary, 0.05));
        }
        card(theme)
            .overflow_hidden()
            .border_color(transparent_black())
            .id(format!("{}-card", spec.id))
            .when(selected, |card| card.bg(hsla(colors.primary, 0.1)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(body)
                    .child(div().flex().flex_none().pr(px(8.0)).children(actions)),
            )
    }

    /// A compact ghost icon button with an accessible label.
    fn action_button(
        &self,
        id: String,
        icon_bytes: &'static [u8],
        label: String,
        color: Hsl,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let selector = id.clone();
        button(
            id,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .action_icon_if(!self.saving, icon_bytes, hsla(color, 1.0), ACTION_ICON)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
    }
}

/// One of the three wide page actions, with its icon and label.
fn wide_action(
    theme: Theme,
    id: &'static str,
    icon_bytes: &'static [u8],
    label: String,
    disabled: bool,
    cx: &mut Context<ThemeSetting>,
    on_click: impl Fn(&mut ThemeSetting, &mut Window, &mut Context<ThemeSetting>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    button(
        id,
        "",
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .flex_1()
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.clone())
    .action_icon_if(!disabled, icon_bytes, hsla(colors.foreground, 1.0), 16.0)
    .child(label)
    .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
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

/// The ANSI palette of a preset, with its saved override merged in.
fn resolved_palette(id: &str, custom_themes: &[CustomTheme]) -> PaletteText {
    crate::app_window::theme::resolve_theme_id(id, custom_themes)
        .map_or_else(PaletteText::default, |resolved| resolved.terminal)
}
