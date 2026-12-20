//! Rendering for the named, filtered theme-library browser.

use gpui_kit::base::InteractiveElementExt;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Sizable, Size};
use gpui_kit::{Div, FontWeight, MouseButton, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::theme::types::CatalogTheme;
use tterm_terminal::theme::PaletteText;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{COPY, ROTATE_CCW, SEARCH, STAR, X, icon};
use tterm_ui::components::input::caret::caret_overlay;
use tterm_ui::components::input::field_fill;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::library::{
    LIBRARY_APPLY_ID, LIBRARY_CANCEL_ID, LIBRARY_COPY_ID, LIBRARY_COUNT_ID, LIBRARY_EMPTY_ID,
    LIBRARY_ERROR_ID, LIBRARY_ID, LIBRARY_LIST_ID, LIBRARY_LOAD_ERROR_ID, LIBRARY_RETRY_ID,
    LIBRARY_ROW_STAR_PREFIX, LIBRARY_SEARCH_CLEAR_ID, LIBRARY_SEARCH_ID, LIBRARY_SOURCE_ID,
    ThemeFilter, row_id,
};
use super::palette_preview::palette_color;
use super::*;

const PANEL_HEIGHT: f32 = 520.0;
const LIST_WIDTH: f32 = 248.0;
const ROW_HEIGHT: f32 = 30.0;
/// Lucide's yellow-500, the fill a starred theme uses.
const STAR_COLOR: Hsl = Hsl::new(48.0, 96.0, 53.0);

impl ThemeSetting {
    /// Renders the browsing panel that replaces the card list.
    pub(crate) fn library_panel(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::THEME_GALLERY_TITLE);
        let mut panel = div()
            .id(LIBRARY_ID)
            .debug_selector(|| LIBRARY_ID.to_string())
            .mt(px(16.0))
            .h(px(PANEL_HEIGHT))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.card, 1.0))
            .track_focus(&self.library.focus)
            .capture_key_down(cx.listener(Self::library_key))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(title),
                    )
                    .child(self.library_search(cx))
                    .child(self.library_filters(cx)),
            )
            .child(
                div()
                    .min_h(px(0.0))
                    .flex()
                    .flex_1()
                    .child(self.library_list(cx))
                    .child(self.library_detail(cx)),
            );
        if let Some(error) = &self.error {
            panel = panel.child(
                div()
                    .id(LIBRARY_ERROR_ID)
                    .debug_selector(|| LIBRARY_ERROR_ID.to_string())
                    .flex_none()
                    .px(px(12.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        panel.child(self.library_footer(cx))
    }

    fn library_search(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let field = self.library.search.clone();
        let label = self.text(cx, keys::THEME_GALLERY_SEARCH);
        let clear_label = self.text(cx, keys::TAB_CLEAR);
        let border = colors.input;
        let filled = !self.library.query.is_empty();
        let mut row = div()
            .id(LIBRARY_SEARCH_ID)
            .debug_selector(|| LIBRARY_SEARCH_ID.to_string())
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .pl(px(10.0))
            .pr(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(border, 1.0))
            .bg(field_fill(self.theme))
            .role(Role::ComboBox)
            .aria_label(label)
            .child(icon(SEARCH, hsla(colors.muted_foreground, 1.0), 14.0))
            .when_some(field.as_ref(), |row, field| {
                row.child(
                    div()
                        .relative()
                        .min_w(px(0.0))
                        .flex_1()
                        .child(
                            Input::new(field)
                                .with_size(Size::Small)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .text_color(hsla(colors.foreground, 1.0)),
                        )
                        .child(caret_overlay(field, self.theme, false)),
                )
            });
        if filled {
            row = row.child(
                div()
                    .id(LIBRARY_SEARCH_CLEAR_ID)
                    .debug_selector(|| LIBRARY_SEARCH_CLEAR_ID.to_string())
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(16.0))
                    .h(px(16.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(clear_label)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_library_search(window, cx);
                    }))
                    .rounded_full()
                    .bg(hsla(colors.input, 1.0))
                    .child(icon(X, hsla(colors.muted_foreground, 1.0), 10.0)),
            );
        }
        row
    }

    /// The tone filters, with a star and a count on the Favorites tab.
    fn library_filters(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let favorites = self.library.favorites.len();
        let mut row = div().flex().items_center().gap(px(4.0));
        for filter in [
            ThemeFilter::All,
            ThemeFilter::Dark,
            ThemeFilter::Light,
            ThemeFilter::Favorites,
        ] {
            let label = self.text(cx, filter.label_key());
            let variant = if self.library.filter == filter {
                Variant::Secondary
            } else {
                Variant::Ghost
            };
            let mut tab = button(
                filter.selector(),
                "",
                variant,
                ButtonSize::Xs,
                ButtonState {
                    disabled: self.saving,
                    ..ButtonState::default()
                },
                self.theme,
            )
            .debug_selector(move || filter.selector().to_string())
            .role(Role::Button)
            .aria_label(label.clone())
            .px(px(8.0));
            if filter == ThemeFilter::Favorites {
                let star = if filter == self.library.filter {
                    colors.foreground
                } else {
                    colors.muted_foreground
                };
                tab = tab
                    .child(icon(STAR, hsla(star, 1.0), 12.0))
                    .child(label)
                    .when(favorites > 0, |tab| {
                        tab.child(
                            div()
                                .flex_none()
                                .text_size(px(10.0))
                                .line_height(px(13.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(favorites.to_string()),
                        )
                    });
            } else {
                tab = tab.child(label);
            }
            row = row.child(tab.on_click(cx.listener(move |this, _, _, cx| {
                this.set_library_filter(filter, cx);
            })));
        }
        row
    }

    fn library_list(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let count = if self.library.catalog.is_some() {
            self.library.count_text(self.locale.read(cx))
        } else {
            self.text(cx, keys::THEME_GALLERY_LOADING)
        };
        let mut list = div()
            .id(LIBRARY_LIST_ID)
            .debug_selector(|| LIBRARY_LIST_ID.to_string())
            .w(px(LIST_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .border_r(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .id(LIBRARY_COUNT_ID)
                    .debug_selector(|| LIBRARY_COUNT_ID.to_string())
                    .flex_none()
                    .px(px(12.0))
                    .py(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .child(count),
            );
        if self.library.load_failed {
            list = list.child(
                div()
                    .id(LIBRARY_LOAD_ERROR_ID)
                    .debug_selector(|| LIBRARY_LOAD_ERROR_ID.to_string())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.text(cx, keys::THEME_GALLERY_LOAD_FAILED))
                    .child(
                        button(
                            LIBRARY_RETRY_ID,
                            self.text(cx, keys::COMMON_RETRY),
                            Variant::Outline,
                            ButtonSize::Xs,
                            ButtonState::default(),
                            self.theme,
                        )
                        .debug_selector(|| LIBRARY_RETRY_ID.to_string())
                        .child(icon(ROTATE_CCW, hsla(colors.foreground, 1.0), 12.0))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.retry_library(window, cx)),
                        ),
                    ),
            );
        } else if self.library.catalog.is_none() {
            list = list.child(
                div()
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::THEME_GALLERY_LOADING)),
            );
        } else {
            let visible = self.library.visible();
            if visible.is_empty() {
                let empty_key = if self.library.filter == ThemeFilter::Favorites
                    && self.library.favorites.is_empty()
                {
                    keys::theme_editor::THEME_GALLERY_NO_FAVORITES
                } else {
                    keys::THEME_GALLERY_NO_MATCH
                };
                list = list.child(
                    div()
                        .id(LIBRARY_EMPTY_ID)
                        .debug_selector(|| LIBRARY_EMPTY_ID.to_string())
                        .p(px(12.0))
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(self.text(cx, empty_key)),
                );
            } else {
                let selected = self.library.selected.clone();
                let current = self.effective_theme(cx).id;
                let mut rows = div()
                    .id("settings-theme-library-rows")
                    .min_h(px(0.0))
                    .flex_1()
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .role(Role::ListBox);
                for theme in visible {
                    rows = rows.child(self.library_row(
                        theme,
                        selected.as_deref() == Some(theme.id.as_str()),
                        current == theme.id,
                        cx,
                    ));
                }
                list = list.child(ScrollContainer::with_tracked_vertical_scrollbar(
                    "settings-theme-library-rows-scroll",
                    &self.library.scroll,
                    rows,
                ));
            }
        }
        list
    }

    fn library_row(
        &self,
        theme: &'static CatalogTheme,
        selected: bool,
        current: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let palette = theme.terminal();
        let background = palette_color(&palette.background, Hsl::new(220.0, 13.0, 12.0));
        let selector = row_id(&theme.id);
        let selector_id = selector.clone();
        let label = theme.name.clone();
        let id = theme.id.clone();
        let row_theme_id = theme.id.clone();
        let favorite = self.library.favorites.iter().any(|fav| fav == &theme.id);
        let star_id = format!("{LIBRARY_ROW_STAR_PREFIX}{}", theme.id);
        let star_selector = star_id.clone();
        let star_label = self.text(
            cx,
            if favorite {
                keys::theme_editor::THEME_GALLERY_UNFAVORITE
            } else {
                keys::theme_editor::THEME_GALLERY_FAVORITE
            },
        );
        let star_color = if favorite {
            STAR_COLOR
        } else {
            colors.muted_foreground
        };
        let swatches = ["red", "green", "yellow", "blue", "magenta", "cyan"]
            .map(|name| palette_field(palette, name))
            .map(|value| {
                div()
                    .flex_none()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(palette_color(&value, Hsl::new(0.0, 0.0, 0.0)))
            });
        div()
            .id(selector)
            .debug_selector(move || selector_id.clone())
            .h(px(ROW_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::ListBoxOption)
            .aria_label(label.clone())
            .aria_selected(selected)
            .when(selected, |row| row.bg(hsla(colors.primary, 0.16)))
            .when(!selected, |row| {
                row.hover(|style| style.bg(hsla(colors.muted, 1.0)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select_library(&id, cx)))
            .on_double_click(cx.listener(move |this, _, window, cx| {
                this.double_click_library(&row_theme_id, window, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .h(px(18.0))
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(background)
                    .children(swatches),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .flex_1()
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(
                        if selected {
                            colors.foreground
                        } else {
                            colors.muted_foreground
                        },
                        1.0,
                    ))
                    .child(theme.name.clone()),
            )
            .when(current || selected, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.primary, 1.0))
                        .child("✓"),
                )
            })
            .child(
                div()
                    .id(star_id)
                    .debug_selector(move || star_selector.clone())
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(star_label)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_favorite(theme.id.clone(), cx);
                    }))
                    .hover(|style| style.bg(hsla(colors.muted, 1.0)))
                    .child(icon(STAR, hsla(star_color, 1.0), 14.0)),
            )
    }

    fn library_footer(&mut self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let apply = self.text(cx, keys::THEME_GALLERY_APPLY);
        let copy = self.text(cx, keys::theme_editor::THEME_GALLERY_COPY);
        let source = self.text(cx, keys::theme_editor::THEME_GALLERY_SOURCE);
        let selected = self.library.selected.is_some();
        let busy = self.saving || self.dialog_busy();
        let apply_enabled = !busy && selected;
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .p(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .id(LIBRARY_SOURCE_ID)
                    .debug_selector(|| LIBRARY_SOURCE_ID.to_string())
                    .flex_none()
                    .cursor_pointer()
                    .rounded(px(3.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .role(Role::Button)
                    .aria_label(source.clone())
                    .hover(|style| style.underline())
                    .on_click(cx.listener(|this, _, _, cx| this.open_catalog_source(cx)))
                    .child(source),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        button(
                            LIBRARY_CANCEL_ID,
                            cancel,
                            Variant::Outline,
                            ButtonSize::Sm,
                            ButtonState {
                                disabled: busy,
                                ..ButtonState::default()
                            },
                            self.theme,
                        )
                        .debug_selector(|| LIBRARY_CANCEL_ID.to_string())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.cancel_library(window, cx);
                        })),
                    )
                    .child(
                        button(
                            LIBRARY_COPY_ID,
                            "",
                            Variant::Outline,
                            ButtonSize::Sm,
                            ButtonState {
                                disabled: !apply_enabled,
                                ..ButtonState::default()
                            },
                            self.theme,
                        )
                        .debug_selector(|| LIBRARY_COPY_ID.to_string())
                        .role(Role::Button)
                        .aria_label(copy.clone())
                        .child(icon(COPY, hsla(colors.foreground, 1.0), 14.0))
                        .child(copy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.copy_library_selection(window, cx);
                        })),
                    )
                    .child(
                        button(
                            LIBRARY_APPLY_ID,
                            apply,
                            Variant::Default,
                            ButtonSize::Sm,
                            ButtonState {
                                disabled: !apply_enabled,
                                ..ButtonState::default()
                            },
                            self.theme,
                        )
                        .debug_selector(|| LIBRARY_APPLY_ID.to_string())
                        .on_click(
                            cx.listener(|this, _, window, cx| this.apply_library(window, cx)),
                        ),
                    ),
            )
    }
}

/// Reads one ANSI palette field by its catalog name.
fn palette_field(palette: &PaletteText, name: &str) -> String {
    match name {
        "red" => palette.red.clone(),
        "green" => palette.green.clone(),
        "yellow" => palette.yellow.clone(),
        "blue" => palette.blue.clone(),
        "magenta" => palette.magenta.clone(),
        "cyan" => palette.cyan.clone(),
        _ => palette.foreground.clone(),
    }
}
