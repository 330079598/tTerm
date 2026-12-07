//! The theme editor modal and the five tab bodies it paints.
//!
//! The card is the reference dialog: a header with its title and a close
//! button, a metadata row, the tab strip with its scrollable colour list
//! beside the live preview, and a footer carrying the inline save error and
//! the two actions. The preview is [`render_theme_live_preview`], which paints
//! the draft alone, so every keystroke and every slider move shows up there
//! without touching the window's own palette.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, Entity, FontWeight, Render, Role, Stateful, Window, div, px, relative,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::icons::{PALETTE, SAVE, TERMINAL, X, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::EditorTab;
use super::fields::{
    COMPONENT_SECTIONS, TERMINAL_GROUPS, TerminalColorField, UiColorField, tab_fields,
};
use super::state::ThemeEditor;
use super::{
    EDITOR_CANCEL_ID, EDITOR_CLOSE_ID, EDITOR_DERIVE_ID, EDITOR_DESCRIPTION_ID, EDITOR_DIALOG_ID,
    EDITOR_ERROR_ID, EDITOR_GENERATE_ID, EDITOR_NAME_ID, EDITOR_PREVIEW_ID, EDITOR_SAVE_ID,
    EDITOR_TITLE_ID, EDITOR_TRAP_ID,
};
use crate::theme_setting::live_preview::{
    ThemeLivePreviewLabels, ThemeLivePreviewSpec, render_theme_live_preview,
};
use crate::theme_setting::palette_preview::{terminal_palette_preview, theme_preview_swatches};

/// The reference dialog is `w-[min(78rem,calc(100vw-2rem))]`; the settings
/// area is narrower than 78rem, so the card keeps the 768 px an 800 px window
/// leaves inside its 16 px gutter.
const DIALOG_WIDTH: f32 = 768.0;
const DIALOG_MAX_HEIGHT: f32 = 520.0;
const DIALOG_RADIUS: f32 = 8.0;
const DIALOG_PADDING: f32 = 20.0;
/// `rounded-md` on the thumbnail panel, `rounded-lg` on the action cards.
const PANEL_RADIUS: f32 = 6.0;
const CARD_RADIUS: f32 = 8.0;
/// The preview column is `22rem` wide in the reference.
const PREVIEW_WIDTH: f32 = 352.0;
/// `size-7` on the close button and `size-4` on its glyph.
const CLOSE_BUTTON: f32 = 28.0;
const CLOSE_GLYPH: f32 = 16.0;
/// `size-4` on the title glyph and the action-card glyphs.
const TITLE_GLYPH: f32 = 16.0;
const ACTION_GLYPH: f32 = 14.0;
const FIELD_LABEL_GAP: f32 = 5.0;

impl Render for ThemeEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.page_theme.colors;
        let typography = self.typography(cx);
        let title = self.text(cx, self.title_key());
        let focus = self.focus_handle();
        let card = div()
            .id(EDITOR_DIALOG_ID)
            .debug_selector(|| EDITOR_DIALOG_ID.to_string())
            .relative()
            .w(px(DIALOG_WIDTH))
            .max_w(relative(1.0))
            .max_h(px(DIALOG_MAX_HEIGHT))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(self.header(cx, typography, title))
            .child(self.body(cx, typography))
            .child(self.footer(cx, typography));
        let trapped = card.focus_trap(EDITOR_TRAP_ID, &focus);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
            .capture_key_down(cx.listener(Self::handle_key))
            .child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(16.0))
                    .child(trapped),
            )
    }
}

impl ThemeEditor {
    fn header(&self, cx: &mut Context<Self>, typography: UiTypography, title: String) -> Div {
        let colors = self.page_theme.colors;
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
                    .id(EDITOR_TITLE_ID)
                    .debug_selector(|| EDITOR_TITLE_ID.to_string())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(title_size)
                    .line_height(title_line)
                    .font_weight(FontWeight(600.0))
                    .child(icon(PALETTE, hsla(colors.foreground, 1.0), TITLE_GLYPH))
                    .child(title),
            )
            .child(self.close_button(colors, close_label, cx))
    }

    fn close_button(&self, colors: Colors, label: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(EDITOR_CLOSE_ID)
            .debug_selector(|| EDITOR_CLOSE_ID.to_string())
            .flex_none()
            .size(px(CLOSE_BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(PANEL_RADIUS))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .child(icon(X, hsla(colors.muted_foreground, 1.0), CLOSE_GLYPH))
            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
    }

    fn body(&self, cx: &mut Context<Self>, typography: UiTypography) -> Stateful<Div> {
        div()
            .id("settings-theme-editor-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap(px(12.0))
            .overflow_y_scroll()
            .px(px(DIALOG_PADDING))
            .py(px(14.0))
            .child(self.metadata(cx, typography))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(16.0))
                    .child(self.form(cx, typography))
                    .child(self.preview(cx, typography)),
            )
    }

    fn metadata(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        div()
            .flex()
            .gap(px(12.0))
            .child(self.text_field(
                cx,
                EDITOR_NAME_ID,
                keys::theme_editor::THEME_EDITOR_NAME,
                self.name_input.clone(),
                typography,
            ))
            .child(self.text_field(
                cx,
                EDITOR_DESCRIPTION_ID,
                keys::theme_editor::THEME_EDITOR_DESCRIPTION,
                self.description_input.clone(),
                typography,
            ))
    }

    fn text_field(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        label: TranslationKey,
        field: Entity<gpui_kit::component::input::InputState>,
        typography: UiTypography,
    ) -> Div {
        let (label_size, label_line) = typography.xs();
        div()
            .flex()
            .flex_1()
            .flex_col()
            .min_w(px(0.0))
            .gap(px(FIELD_LABEL_GAP))
            .child(
                div()
                    .text_size(label_size)
                    .line_height(label_line)
                    .font_weight(FontWeight(500.0))
                    .child(self.text(cx, label)),
            )
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .child(input(
                        &field,
                        InputOptions {
                            theme: Some(self.page_theme),
                            disabled: self.is_saving(),
                            ..InputOptions::default()
                        },
                    )),
            )
    }

    fn form(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let body_id = self.active_tab().body_selector();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(10.0))
            .child(self.tab_strip(cx))
            .child(
                div()
                    .id(body_id.clone())
                    .debug_selector(move || body_id.clone())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(self.tab_body(cx, typography)),
            )
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.page_theme;
        let active = self.active_tab();
        let disabled = self.is_saving();
        let mut strip = div().flex().flex_wrap().gap(px(4.0));
        for tab in EditorTab::ALL {
            let selector = tab.selector();
            let label = self.text(cx, tab.label());
            let variant = if tab == active {
                Variant::Default
            } else {
                Variant::Outline
            };
            strip = strip.child(
                button(
                    selector.clone(),
                    label.clone(),
                    variant,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(tab == active)
                .on_click(cx.listener(move |this, _, _, cx| this.select_tab(tab, cx))),
            );
        }
        strip
    }

    fn tab_body(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        match self.active_tab() {
            EditorTab::Basic | EditorTab::Status | EditorTab::Tabs => {
                self.ui_rows(&tab_fields(self.active_tab()))
            }
            EditorTab::Components => self.component_rows(cx, typography),
            EditorTab::Terminal => self.terminal_body(cx, typography),
        }
    }

    fn ui_rows(&self, fields: &[UiColorField]) -> Div {
        let mut column = div().flex().flex_col().gap(px(6.0));
        for field in fields {
            if let Some(picker) = self.ui_picker(*field) {
                column = column.child(picker.clone());
            }
        }
        column
    }

    fn component_rows(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let mut column = div().flex().flex_col().gap(px(12.0));
        for section in COMPONENT_SECTIONS {
            let title = self.text(cx, section.title);
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_label(self.page_theme, typography, title))
                    .child(self.ui_rows(section.fields)),
            );
        }
        column
    }

    fn terminal_body(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let colors = self.page_theme.colors;
        let (head_size, head_line) = typography.sm();
        let (hint_size, hint_line) = typography.xs();
        let heading = self.text(cx, keys::theme_editor::THEME_EDITOR_TERMINAL_PREVIEW);
        let hint = self.text(cx, keys::theme_editor::THEME_EDITOR_TERMINAL_PREVIEW_DESC);
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .font_weight(FontWeight(500.0))
                                            .text_size(head_size)
                                            .line_height(head_line)
                                            .child(heading),
                                    )
                                    .child(
                                        div()
                                            .text_size(hint_size)
                                            .line_height(hint_line)
                                            .text_color(hsla(colors.muted_foreground, 1.0))
                                            .child(hint),
                                    ),
                            )
                            .child(theme_preview_swatches(self.palette(), true)),
                    )
                    .child(
                        div()
                            .rounded(px(PANEL_RADIUS))
                            .border(px(1.0))
                            .border_color(hsla(colors.border, 1.0))
                            .overflow_hidden()
                            .child(terminal_palette_preview(self.palette(), typography)),
                    ),
            )
            .child(self.palette_action(
                cx,
                typography,
                PaletteAction {
                    title: keys::theme_editor::THEME_EDITOR_TERMINAL_AUTO_GENERATE,
                    description: keys::theme_editor::THEME_EDITOR_TERMINAL_AUTO_GENERATE_DESC,
                    button_id: EDITOR_GENERATE_ID,
                    button_label: keys::theme_editor::THEME_EDITOR_GENERATE_PALETTE,
                    glyph: PALETTE,
                    action: Self::generate_action,
                },
            ))
            .child(self.palette_action(
                cx,
                typography,
                PaletteAction {
                    title: keys::theme_editor::THEME_EDITOR_DERIVE_COLORS,
                    description: keys::theme_editor::THEME_EDITOR_DERIVE_COLORS_DESC,
                    button_id: EDITOR_DERIVE_ID,
                    button_label: keys::theme_editor::THEME_EDITOR_DERIVE_COLORS_ACTION,
                    glyph: TERMINAL,
                    action: Self::derive_action,
                },
            ));
        for group in TERMINAL_GROUPS {
            let title = self.text(cx, group.title);
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_label(self.page_theme, typography, title))
                    .child(self.terminal_rows(group.fields)),
            );
        }
        column
    }

    fn terminal_rows(&self, fields: &[TerminalColorField]) -> Div {
        let mut column = div().flex().flex_col().gap(px(6.0));
        for field in fields {
            if let Some(picker) = self.terminal_picker(*field) {
                column = column.child(picker.clone());
            }
        }
        column
    }

    fn palette_action(
        &self,
        cx: &mut Context<Self>,
        typography: UiTypography,
        spec: PaletteAction,
    ) -> Div {
        let PaletteAction {
            title,
            description,
            button_id,
            button_label,
            glyph,
            action,
        } = spec;
        let theme = self.page_theme;
        let colors = theme.colors;
        let title = self.text(cx, title);
        let description = self.text(cx, description);
        let label = self.text(cx, button_label);
        let (title_size, title_line) = typography.sm();
        let (body_size, body_line) = typography.xs();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(10.0))
            .rounded(px(CARD_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.muted, 0.4))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .text_size(title_size)
                            .line_height(title_line)
                            .font_weight(FontWeight(500.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(body_size)
                            .line_height(body_line)
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description),
                    ),
            )
            .child(
                button(
                    button_id,
                    label.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled: self.is_saving(),
                        ..ButtonState::default()
                    },
                    theme,
                )
                .flex_none()
                .debug_selector(move || button_id.to_string())
                .role(Role::Button)
                .aria_label(label)
                .child(icon(glyph, hsla(colors.foreground, 1.0), ACTION_GLYPH))
                .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx))),
            )
    }

    fn preview(&self, cx: &mut Context<Self>, typography: UiTypography) -> Stateful<Div> {
        let labels = preview_labels(self.locale.read(cx));
        let spec = ThemeLivePreviewSpec {
            colors: self.colors().clone(),
            terminal: self.palette().clone(),
            theme: self.page_theme,
            typography,
            labels,
        };
        div()
            .id(EDITOR_PREVIEW_ID)
            .debug_selector(|| EDITOR_PREVIEW_ID.to_string())
            .w(px(PREVIEW_WIDTH))
            .flex_none()
            .child(render_theme_live_preview(spec))
    }

    fn footer(&self, cx: &mut Context<Self>, typography: UiTypography) -> Div {
        let theme = self.page_theme;
        let colors = theme.colors;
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
        let error = self.error().map(|error| {
            div()
                .id(EDITOR_ERROR_ID)
                .debug_selector(|| EDITOR_ERROR_ID.to_string())
                .text_size(error_size)
                .line_height(error_line)
                .text_color(hsla(colors.destructive, 1.0))
                .child(error.to_string())
                .into_any_element()
        });
        row = row.child(div().flex_1().min_w(px(0.0)).children(error));
        let cancel = self.text(cx, keys::COMMON_CANCEL);
        let save = self.text(cx, keys::COMMON_SAVE);
        let saving = self.is_saving();
        let mut cancel_button = button(
            EDITOR_CANCEL_ID,
            cancel.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: saving,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel);
        if !saving {
            cancel_button =
                cancel_button.on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)));
        }
        let disabled = !self.can_save();
        let mut save_button = button(
            EDITOR_SAVE_ID,
            save.clone(),
            Variant::Default,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_SAVE_ID.to_string())
        .role(Role::Button)
        .aria_label(save)
        .child(icon(
            SAVE,
            hsla(colors.primary_foreground, 1.0),
            ACTION_GLYPH,
        ));
        if !disabled {
            save_button =
                save_button.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        }
        row.child(cancel_button).child(save_button)
    }

    fn generate_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.generate_palette(cx);
    }

    fn derive_action(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.derive_colors(cx);
    }
}

/// The text and identity of one palette action card.
struct PaletteAction {
    title: TranslationKey,
    description: TranslationKey,
    button_id: &'static str,
    button_label: TranslationKey,
    glyph: &'static [u8],
    action: fn(&mut ThemeEditor, &mut Window, &mut Context<ThemeEditor>),
}

/// One translated section heading.
fn section_label(theme: Theme, typography: UiTypography, label: String) -> Div {
    let (size, line) = typography.sm();
    div()
        .font_weight(FontWeight(500.0))
        .text_size(size)
        .line_height(line)
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(label)
}

/// The live preview's labels, from the `themeEditor.preview.*` keys.
fn preview_labels(locale: &crate::locale::Locale) -> ThemeLivePreviewLabels {
    let text = |key: TranslationKey| label(locale, TranslationRequest::new(key));
    ThemeLivePreviewLabels {
        title: text(keys::theme_editor::THEME_EDITOR_PREVIEW_TITLE),
        description: text(keys::theme_editor::THEME_EDITOR_PREVIEW_DESCRIPTION),
        window_title: text(keys::theme_editor::THEME_EDITOR_PREVIEW_WINDOW_TITLE),
        local_tab: text(keys::theme_editor::THEME_EDITOR_PREVIEW_LOCAL_TAB),
        ssh_tab: text(keys::theme_editor::THEME_EDITOR_PREVIEW_SSH_TAB),
        connection_settings: text(keys::theme_editor::THEME_EDITOR_PREVIEW_CONNECTION_SETTINGS),
        connection_description: text(
            keys::theme_editor::THEME_EDITOR_PREVIEW_CONNECTION_DESCRIPTION,
        ),
        connect: text(keys::theme_editor::THEME_EDITOR_PREVIEW_CONNECT),
        cancel: text(keys::COMMON_CANCEL),
        success: text(keys::theme_editor::THEME_EDITOR_PREVIEW_SUCCESS),
        warning: text(keys::theme_editor::THEME_EDITOR_PREVIEW_WARNING),
        danger: text(keys::theme_editor::THEME_EDITOR_PREVIEW_DANGER),
        ready_in: text(keys::theme_editor::THEME_EDITOR_PREVIEW_READY_IN),
        updated: text(keys::theme_editor::THEME_EDITOR_PREVIEW_UPDATED),
        contrast_text: text(keys::theme_editor::THEME_EDITOR_PREVIEW_CONTRAST_TEXT),
        contrast_primary: text(keys::theme_editor::THEME_EDITOR_PREVIEW_CONTRAST_PRIMARY),
        contrast_card: text(keys::theme_editor::THEME_EDITOR_PREVIEW_CONTRAST_CARD),
    }
}

fn label(locale: &crate::locale::Locale, request: TranslationRequest<'_>) -> String {
    let key = request.key;
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a theme editor label: {error}");
        key.as_str().to_string()
    })
}
