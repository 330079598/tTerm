//! The theme import modal and the two columns it paints.
//!
//! The card is the reference dialog: a header with its title and a close
//! button, the source column (description, file picker, paste field and the
//! parse result) beside the live preview, and a footer carrying the inline save
//! error and the two actions. The preview is [`render_theme_live_preview`], so
//! a scheme shows exactly as the theme editor would paint it.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Render, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::theme::import::ThemeFileFormat;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{DOWNLOAD, FILE_UP, X};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_foreground, modal_max_height, modal_recessed_surface,
    modal_scrim, modal_shadow, modal_surface, modal_viewport_frame, modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::source::ImportedTheme;
use super::{
    IMPORT_CANCEL_ID, IMPORT_CHOOSE_FILE_ID, IMPORT_CLOSE_ID, IMPORT_CONFIRM_ID,
    IMPORT_DESCRIPTION_ID, IMPORT_DETECTED_ID, IMPORT_DIALOG_ID, IMPORT_ERROR_ID,
    IMPORT_FILE_NAME_ID, IMPORT_LIST_ID, IMPORT_NAME_ID, IMPORT_PREVIEW_EMPTY_ID,
    IMPORT_PREVIEW_ID, IMPORT_ROW_PREFIX, IMPORT_SAVE_ERROR_ID, IMPORT_TEXT_ID, IMPORT_TITLE_ID,
    IMPORT_TRAP_ID, ThemeImportDialog,
};
use crate::settings::theme::live_preview::{
    ThemeLivePreviewSpec, render_theme_live_preview, theme_live_preview_labels,
};
use crate::settings::theme::palette_preview::theme_preview_swatches;

/// The reference dialog is `w-[min(60rem,calc(100vw-2rem))]`, clamped to the
/// viewport on narrow windows by the shared modal sizing helpers.
const DIALOG_WIDTH: f32 = 860.0;
const DIALOG_MAX_HEIGHT: f32 = 680.0;
const DIALOG_RADIUS: f32 = 8.0;
const DIALOG_PADDING: f32 = 20.0;
/// The preview column is `20rem` wide in the reference.
const PREVIEW_WIDTH: f32 = 320.0;
/// `h-40` on the paste field.
const SOURCE_FIELD_HEIGHT: f32 = 160.0;
/// `max-h-48` on the scheme list.
const LIST_MAX_HEIGHT: f32 = 192.0;
const PANEL_RADIUS: f32 = 6.0;
const ROW_RADIUS: f32 = 4.0;
/// The preview placeholder is `min-h-48` tall.
const PREVIEW_MIN_HEIGHT: f32 = 192.0;
/// `size-7` on the close button and `size-4` on its glyph.
const CLOSE_BUTTON: f32 = 28.0;
const CLOSE_GLYPH: f32 = 16.0;
/// `size-4` on the title glyph and the action glyphs.
const TITLE_GLYPH: f32 = 16.0;
const ACTION_GLYPH: f32 = 14.0;
const FIELD_LABEL_GAP: f32 = 5.0;

impl Render for ThemeImportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let typography = self.typography(cx);
        let title = self.text(cx, keys::theme_editor::THEME_IMPORT_TITLE);
        let focus = self.focus_handle();
        let card = div()
            .id(IMPORT_DIALOG_ID)
            .debug_selector(|| IMPORT_DIALOG_ID.to_string())
            .relative()
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_w_full()
            .max_h(modal_max_height(viewport, DIALOG_MAX_HEIGHT))
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(self.theme, false))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .child(self.header(cx, typography, title))
            .child(self.body(cx, typography))
            .child(self.footer(cx, typography));
        let trapped = card.focus_trap(IMPORT_TRAP_ID, &focus);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(self.theme))
            .capture_key_down(cx.listener(Self::handle_key))
            .child(modal_viewport_frame(trapped))
    }
}

impl ThemeImportDialog {
    fn header(&self, cx: &mut Context<Self>, typography: UiTypography, title: String) -> Div {
        let theme = self.theme;
        let colors = theme.colors;
        let title_size = typography.px(16.0);
        let title_line = typography.px(20.0);
        let close_label = self.text(cx, keys::COMMON_CLOSE);
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(DIALOG_PADDING))
            .py(px(14.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .id(IMPORT_TITLE_ID)
                    .debug_selector(|| IMPORT_TITLE_ID.to_string())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(title_size)
                    .line_height(title_line)
                    .font_weight(FontWeight(600.0))
                    .action_icon(DOWNLOAD, hsla(colors.foreground, 1.0), TITLE_GLYPH)
                    .child(title),
            )
            .child(
                div()
                    .id(IMPORT_CLOSE_ID)
                    .debug_selector(|| IMPORT_CLOSE_ID.to_string())
                    .flex_none()
                    .size(px(CLOSE_BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(PANEL_RADIUS))
                    .cursor_pointer()
                    .hover(move |style| style.bg(modal_close_hover(theme)))
                    .role(Role::Button)
                    .aria_label(close_label)
                    .action_icon(X, hsla(colors.muted_foreground, 1.0), CLOSE_GLYPH)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
            )
    }

    fn body(&self, cx: &mut Context<Self>, typography: UiTypography) -> ScrollContainer {
        ScrollContainer::with_vertical_scrollbar(
            "settings-theme-import-body-scroll",
            div()
                .id("settings-theme-import-body")
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .px(px(DIALOG_PADDING))
                .py(px(14.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(16.0))
                        .child(self.source_column(cx, typography))
                        .child(self.preview_column(cx, typography)),
                ),
        )
    }

    fn source_column(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let colors = self.theme.colors;
        let (description_size, description_line) = typography.xs();
        let description = self.text(cx, keys::theme_editor::THEME_IMPORT_DESCRIPTION);
        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(10.0))
            .child(
                div()
                    .id(IMPORT_DESCRIPTION_ID)
                    .debug_selector(|| IMPORT_DESCRIPTION_ID.to_string())
                    .text_size(description_size)
                    .line_height(description_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(self.choose_row(cx, typography))
            .child(self.paste_field(cx, typography));
        if let Some(error) = self.error_text(cx) {
            column = column.child(inline_error(
                self.theme,
                typography,
                IMPORT_ERROR_ID,
                &error,
            ));
        }
        if let Some(parsed) = self
            .parsed
            .as_ref()
            .and_then(|outcome| outcome.as_ref().ok())
        {
            column = column.child(self.detected(cx, typography, parsed.format));
            if self.is_multi() {
                column = column.child(self.scheme_list(cx, typography));
            } else if !self.themes().is_empty() {
                column = column.child(self.name_field(cx, typography));
            }
        }
        column
    }

    /// The file button and the picked file's name beside it.
    fn choose_row(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::theme_editor::THEME_IMPORT_CHOOSE_FILE);
        let (name_size, name_line) = typography.xs();
        let button = button(
            IMPORT_CHOOSE_FILE_ID,
            label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.saving || self.is_picking(),
                ..ButtonState::default()
            },
            self.theme,
        )
        .flex_none()
        .debug_selector(|| IMPORT_CHOOSE_FILE_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .action_icon_if(
            !self.saving && !self.is_picking(),
            FILE_UP,
            hsla(colors.foreground, 1.0),
            ACTION_GLYPH,
        );
        let mut row =
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(if self.saving || self.is_picking() {
                    button
                } else {
                    button.on_click(cx.listener(|this, _, window, cx| this.choose_file(window, cx)))
                });
        if let Some(file_name) = &self.file_name {
            row = row.child(
                div()
                    .id(IMPORT_FILE_NAME_ID)
                    .debug_selector(|| IMPORT_FILE_NAME_ID.to_string())
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(name_size)
                    .line_height(name_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(file_name.clone()),
            );
        }
        row
    }

    /// The labelled multi-line paste field.
    fn paste_field(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::theme_editor::THEME_IMPORT_PASTE_LABEL);
        let (label_size, label_line) = typography.xs();
        div()
            .flex()
            .flex_col()
            .gap(px(FIELD_LABEL_GAP))
            .child(
                div()
                    .text_size(label_size)
                    .line_height(label_line)
                    .font_weight(FontWeight(500.0))
                    .child(label),
            )
            .child(
                div()
                    .id(IMPORT_TEXT_ID)
                    .debug_selector(|| IMPORT_TEXT_ID.to_string())
                    .w_full()
                    .h(px(SOURCE_FIELD_HEIGHT))
                    .flex_none()
                    .rounded(px(PANEL_RADIUS))
                    .border(px(1.0))
                    .border_color(hsla(colors.input, 1.0))
                    .bg(modal_recessed_surface(self.theme))
                    .child(
                        Textarea::new(&self.source_input)
                            .appearance(false)
                            .bordered(false)
                            .size_full()
                            .p(px(8.0))
                            .font_family("monospace")
                            .text_size(px(11.0))
                            .text_color(hsla(colors.foreground, 1.0)),
                    ),
            )
    }

    /// The detected format, and how many schemes a multi-scheme file holds.
    fn detected(
        &self,
        cx: &mut Context<Self>,
        typography: UiTypography,
        format: ThemeFileFormat,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (size, line) = typography.xs();
        let detected = super::source::detected_line(self.locale.read(cx), format);
        let mut row = div()
            .id(IMPORT_DETECTED_ID)
            .debug_selector(|| IMPORT_DETECTED_ID.to_string())
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(size)
            .line_height(line)
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(detected);
        if self.is_multi() {
            let count = super::source::scheme_count_line(self.locale.read(cx), self.themes().len());
            row = row.child(div().child("·")).child(
                div()
                    .id("settings-theme-import-count")
                    .debug_selector(|| "settings-theme-import-count".to_string())
                    .child(count),
            );
        }
        row
    }

    /// The editable name of a single-scheme file.
    fn name_field(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let label = self.text(cx, keys::theme_editor::THEME_EDITOR_NAME);
        let (size, line) = typography.xs();
        div()
            .flex()
            .flex_col()
            .gap(px(FIELD_LABEL_GAP))
            .child(
                div()
                    .text_size(size)
                    .line_height(line)
                    .font_weight(FontWeight(500.0))
                    .child(label),
            )
            .child(
                div()
                    .id(IMPORT_NAME_ID)
                    .debug_selector(|| IMPORT_NAME_ID.to_string())
                    .child(input(
                        &self.name_input,
                        InputOptions {
                            theme: Some(self.theme),
                            disabled: self.saving,
                            ..InputOptions::default()
                        },
                    )),
            )
    }

    /// The selectable rows of a multi-scheme file.
    fn scheme_list(&self, cx: &mut Context<Self>, typography: UiTypography) -> ScrollContainer {
        let colors = self.theme.colors;
        let mut list = div()
            .id(IMPORT_LIST_ID)
            .debug_selector(|| IMPORT_LIST_ID.to_string())
            .max_h(px(LIST_MAX_HEIGHT))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .rounded(px(PANEL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .p(px(4.0))
            .role(Role::ListBox)
            .track_focus(&self.list_focus);
        for (index, theme) in self.themes().iter().enumerate() {
            list = list.child(self.scheme_row(cx, typography, index, theme));
        }
        ScrollContainer::with_vertical_scrollbar("settings-theme-import-list-scroll", list)
    }

    fn scheme_row(
        &self,
        cx: &mut Context<Self>,
        typography: UiTypography,
        index: usize,
        theme: &ImportedTheme,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let selected = index == self.selected_index;
        let selector = format!("{IMPORT_ROW_PREFIX}{index}");
        let debug = selector.clone();
        let (size, line) = typography.xs();
        div()
            .id(selector)
            .debug_selector(move || debug.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .role(Role::ListBoxOption)
            .aria_selected(selected)
            .when(selected, |row| row.bg(hsla(colors.primary, 0.15)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_scheme(index, window, cx);
            }))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(size)
                    .line_height(line)
                    .child(theme.name.clone()),
            )
            .child(theme_preview_swatches(&theme.terminal, true))
    }

    fn preview_column(&self, cx: &mut Context<Self>, typography: UiTypography) -> Stateful<Div> {
        let column = div()
            .id(IMPORT_PREVIEW_ID)
            .debug_selector(|| IMPORT_PREVIEW_ID.to_string())
            .w(px(PREVIEW_WIDTH))
            .flex_none()
            .min_w(px(0.0));
        let Some(theme) = self.previewed() else {
            return column.child(self.empty_preview(cx, typography));
        };
        let spec = ThemeLivePreviewSpec {
            colors: theme.colors.clone(),
            terminal: theme.terminal.clone(),
            theme: self.theme,
            typography,
            labels: theme_live_preview_labels(self.locale.read(cx)),
        };
        column.child(render_theme_live_preview(spec))
    }

    /// The dashed box the reference shows until a theme can be read.
    fn empty_preview(&self, cx: &mut Context<Self>, typography: UiTypography) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (size, line) = typography.xs();
        let message = self.text(cx, keys::theme_editor::THEME_IMPORT_PREVIEW_EMPTY);
        div()
            .id(IMPORT_PREVIEW_EMPTY_ID)
            .debug_selector(|| IMPORT_PREVIEW_EMPTY_ID.to_string())
            .w_full()
            .min_h(px(PREVIEW_MIN_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_dashed()
            .border_color(hsla(colors.border, 1.0))
            .text_size(size)
            .line_height(line)
            .text_color(hsla(colors.muted_foreground, 1.0))
            .text_center()
            .child(message)
    }

    fn footer(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let colors = self.theme.colors;
        let (error_size, error_line) = typography.xs();
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .px(px(DIALOG_PADDING))
            .py(px(12.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        let error = self.save_error.clone().map(|error| {
            div()
                .id(IMPORT_SAVE_ERROR_ID)
                .debug_selector(|| IMPORT_SAVE_ERROR_ID.to_string())
                .text_size(error_size)
                .line_height(error_line)
                .text_color(hsla(colors.destructive, 1.0))
                .child(error)
                .into_any_element()
        });
        row = row.child(div().flex_1().min_w(px(0.0)).children(error));
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let mut cancel_button = button(
            IMPORT_CANCEL_ID,
            cancel.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| IMPORT_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel);
        if !self.saving {
            cancel_button =
                cancel_button.on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
        }
        let label = self.confirm_label(cx);
        let disabled = !self.can_import();
        let mut confirm_button = button(
            IMPORT_CONFIRM_ID,
            label.clone(),
            Variant::Default,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| IMPORT_CONFIRM_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .action_icon_if(
            !disabled,
            DOWNLOAD,
            hsla(colors.primary_foreground, 1.0),
            ACTION_GLYPH,
        );
        if !disabled {
            confirm_button =
                confirm_button.on_click(cx.listener(|this, _, window, cx| this.import(window, cx)));
        }
        row.child(cancel_button).child(confirm_button)
    }

    /// `Import and apply` for one scheme, `Import 3 themes` for several.
    fn confirm_label(&self, cx: &mut Context<Self>) -> String {
        if self.themes().len() <= 1 {
            return self.text(cx, keys::theme_editor::THEME_IMPORT_IMPORT_AND_APPLY);
        }
        super::source::import_all_label(self.locale.read(cx), self.themes().len())
    }
}

/// The inline banner a parse, a read or a write failure leaves.
fn inline_error(
    theme: Theme,
    typography: UiTypography,
    id: &'static str,
    message: &str,
) -> Stateful<Div> {
    let (size, line) = typography.xs();
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(8.0))
        .rounded(px(PANEL_RADIUS))
        .border(px(1.0))
        .border_color(hsla(theme.colors.destructive, 0.4))
        .bg(hsla(theme.colors.destructive, 0.1))
        .text_size(size)
        .line_height(line)
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(message.to_string())
}
