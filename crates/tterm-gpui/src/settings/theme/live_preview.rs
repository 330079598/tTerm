//! The theme editor's live preview.
//!
//! The preview paints a candidate [`ThemeColors`] and [`PaletteText`] as a
//! miniature window and terminal, then checks the three text/background pairs
//! WCAG cares about. It reads nothing from the saved configuration, so the
//! editor can show an unsaved draft without touching the window's own theme;
//! only the outer frame uses the page theme passed in the spec.
//!
//! The terminal sample reuses [`palette_preview`](super::palette_preview): the
//! same colour resolution and the same prompt shapes the theme cards and the
//! library detail panel draw, only shortened to three lines so the whole
//! preview fits beside the editor's colour fields.

use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, Hsla, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_terminal::theme::{PaletteText, ThemeColors, color_to_hex, contrast_ratio};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::palette_preview::{hsl_color, palette_color};

/// The preview frame and the three contrast cards.
pub(crate) const LIVE_PREVIEW_ID: &str = "settings-theme-live-preview";
pub(crate) const CONTRAST_TEXT_ID: &str = "settings-theme-contrast-text";
pub(crate) const CONTRAST_PRIMARY_ID: &str = "settings-theme-contrast-primary";
pub(crate) const CONTRAST_CARD_ID: &str = "settings-theme-contrast-card";

/// `rounded-2xl` on the frame and `rounded-xl` on the two samples.
const FRAME_RADIUS: f32 = 16.0;
const SAMPLE_RADIUS: f32 = 12.0;
/// `rounded-lg` on the connection card and the contrast cards.
const CARD_RADIUS: f32 = 8.0;
/// `rounded-md` on the buttons and badges.
const CONTROL_RADIUS: f32 = 6.0;
/// `space-y-4 p-4` inside the candidate background.
const CONTENT_PADDING: f32 = 16.0;
const CONTENT_GAP: f32 = 16.0;
/// `size-2.5` on the three title-bar dots.
const WINDOW_DOT: f32 = 10.0;
/// `gap-1.5` between those dots.
const DOT_GAP: f32 = 6.0;
/// The active tab's `2.5px` top stripe.
const TAB_STRIPE: f32 = 2.5;
/// `space-y-3` inside the window body.
const BODY_GAP: f32 = 12.0;
/// `#f87171`, `#facc15` and `#4ade80`, the three window dots.
const DOT_RED: Hsl = Hsl::new(0.0, 93.0, 71.0);
const DOT_YELLOW: Hsl = Hsl::new(48.0, 96.0, 53.0);
const DOT_GREEN: Hsl = Hsl::new(142.0, 69.0, 58.0);

/// The editor preview's labels, from the `themeEditor.preview.*` keys.
///
/// The theme editor and the theme importer paint the same sample, so they
/// read the same catalogue keys through this one helper.
pub(crate) fn theme_live_preview_labels(locale: &crate::locale::Locale) -> ThemeLivePreviewLabels {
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
        eprintln!("tterm-gpui: failed to translate a theme preview label: {error}");
        key.as_str().to_string()
    })
}

/// The candidate palette and every label the preview paints.
///
/// The labels come from the caller so the preview stays a pure paint with no
/// locale access; the editor passes the translated strings from
/// `themeEditor.preview.*`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ThemeLivePreviewSpec {
    /// The interface colours the editor is drafting.
    pub(crate) colors: ThemeColors,
    /// The terminal palette the editor is drafting.
    pub(crate) terminal: PaletteText,
    /// The page's own palette, which draws the frame and its heading.
    pub(crate) theme: Theme,
    pub(crate) typography: UiTypography,
    pub(crate) labels: ThemeLivePreviewLabels,
}

/// The text strings the preview shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ThemeLivePreviewLabels {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) window_title: String,
    pub(crate) local_tab: String,
    pub(crate) ssh_tab: String,
    pub(crate) connection_settings: String,
    pub(crate) connection_description: String,
    /// The primary button's label, `connection.connect` in the reference.
    pub(crate) connect: String,
    /// The secondary button's label, `common.cancel` in the reference.
    pub(crate) cancel: String,
    pub(crate) success: String,
    pub(crate) warning: String,
    pub(crate) danger: String,
    pub(crate) ready_in: String,
    pub(crate) updated: String,
    pub(crate) contrast_text: String,
    pub(crate) contrast_primary: String,
    pub(crate) contrast_card: String,
}

/// A WCAG conformance level, with the same thresholds `colorUtils.ts` users
/// read: 7:1, 4.5:1 and 3:1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContrastLevel {
    Aaa,
    Aa,
    AaLarge,
    Low,
}

impl ContrastLevel {
    /// The level a ratio reaches; an unreadable pair never passes.
    pub(crate) fn classify(ratio: Option<f64>) -> Self {
        match ratio {
            Some(value) if value >= 7.0 => Self::Aaa,
            Some(value) if value >= 4.5 => Self::Aa,
            Some(value) if value >= 3.0 => Self::AaLarge,
            _ => Self::Low,
        }
    }

    /// The short badge the contrast card shows.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Aaa => "AAA",
            Self::Aa => "AA",
            Self::AaLarge => "AA Large",
            Self::Low => "Fail",
        }
    }

    /// The colour of the level badge: green for a pass, amber for large text
    /// and red for a failure.
    fn color(self) -> Hsla {
        let color = match self {
            Self::Aaa | Self::Aa => Hsl::new(142.0, 72.0, 42.0),
            Self::AaLarge => Hsl::new(38.0, 92.0, 52.0),
            Self::Low => Hsl::new(0.0, 84.0, 60.0),
        };
        hsla(color, 1.0)
    }
}

/// The contrast of two stored colours, or `None` when either is not a colour.
pub(crate) fn preview_contrast(first: &str, second: &str) -> Option<f64> {
    contrast_ratio(&color_to_hex(first)?, &color_to_hex(second)?)
}

/// `12.3:1`, or `--:1` when the pair cannot be read.
pub(crate) fn format_contrast_ratio(ratio: Option<f64>) -> String {
    ratio.map_or_else(|| "--:1".to_string(), |value| format!("{value:.1}:1"))
}

/// `ThemeLivePreview`: the frame, the two samples and the contrast checks.
pub(crate) fn render_theme_live_preview(spec: ThemeLivePreviewSpec) -> Stateful<Div> {
    let page = spec.theme;
    let colors = page.colors;
    let typography = spec.typography;
    let labels = &spec.labels;
    let candidate = PreviewColors::new(&spec.colors);
    let (title_size, title_line) = typography.base();
    let (body_size, body_line) = typography.xs();
    div()
        .id(LIVE_PREVIEW_ID)
        .debug_selector(|| LIVE_PREVIEW_ID.to_string())
        .flex()
        .flex_col()
        .rounded(px(FRAME_RADIUS))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.card, 1.0))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(16.0))
                .py(px(12.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(
                    div()
                        .text_size(title_size)
                        .line_height(title_line)
                        .font_weight(FontWeight(600.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(labels.title.clone()),
                )
                .child(
                    div()
                        .text_size(body_size)
                        .line_height(body_line)
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(labels.description.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(CONTENT_GAP))
                .p(px(CONTENT_PADDING))
                .bg(candidate.background)
                .text_color(candidate.foreground)
                .child(chrome(&candidate, typography, labels))
                .child(terminal_sample(
                    &candidate,
                    &spec.terminal,
                    typography,
                    labels,
                ))
                .child(contrast_cards(&spec.colors, &candidate, typography, labels)),
        )
}

/// The colours the miniature window reads, resolved once with the default
/// dark theme's value beside each candidate one.
struct PreviewColors {
    background: Hsla,
    foreground: Hsla,
    card: Hsla,
    card_foreground: Hsla,
    border: Hsla,
    titlebar: Hsla,
    tab_active: Hsla,
    tab_active_border: Hsla,
    tab_background: Hsla,
    muted_foreground: Hsla,
    primary: Hsla,
    primary_foreground: Hsla,
    secondary: Hsla,
    secondary_foreground: Hsla,
    success: Hsla,
    success_foreground: Hsla,
    warning: Hsla,
    warning_foreground: Hsla,
    destructive: Hsla,
    destructive_foreground: Hsla,
}

impl PreviewColors {
    fn new(colors: &ThemeColors) -> Self {
        let base = ThemeColors::dark_default();
        let color = |value: &str, fallback: &str| palette_color(value, hsl_color(fallback));
        Self {
            background: color(&colors.background, &base.background),
            foreground: color(&colors.foreground, &base.foreground),
            card: color(&colors.card, &base.card),
            card_foreground: color(&colors.card_foreground, &base.card_foreground),
            border: color(&colors.border, &base.border),
            titlebar: color(&colors.titlebar, &base.titlebar),
            tab_active: color(&colors.tab_active, &base.tab_active),
            tab_active_border: color(&colors.tab_active_border, &base.tab_active_border),
            tab_background: color(&colors.tab_background, &base.tab_background),
            muted_foreground: color(&colors.muted_foreground, &base.muted_foreground),
            primary: color(&colors.primary, &base.primary),
            primary_foreground: color(&colors.primary_foreground, &base.primary_foreground),
            secondary: color(&colors.secondary, &base.secondary),
            secondary_foreground: color(&colors.secondary_foreground, &base.secondary_foreground),
            success: color(&colors.success, &base.success),
            success_foreground: color(&colors.success_foreground, &base.success_foreground),
            warning: color(&colors.warning, &base.warning),
            warning_foreground: color(&colors.warning_foreground, &base.warning_foreground),
            destructive: color(&colors.destructive, &base.destructive),
            destructive_foreground: color(
                &colors.destructive_foreground,
                &base.destructive_foreground,
            ),
        }
    }
}

/// The miniature application window: title bar, tabs, a card and a badge row.
fn chrome(
    preview: &PreviewColors,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let title_size = typography.px(11.0);
    let title_line = typography.px(14.0);
    div()
        .flex()
        .flex_col()
        .rounded(px(SAMPLE_RADIUS))
        .border(px(1.0))
        .border_color(preview.border)
        .bg(preview.card)
        .text_color(preview.card_foreground)
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(8.0))
                .bg(preview.titlebar)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(DOT_GAP))
                        .child(window_dot(DOT_RED))
                        .child(window_dot(DOT_YELLOW))
                        .child(window_dot(DOT_GREEN)),
                )
                .child(
                    div()
                        .text_size(title_size)
                        .line_height(title_line)
                        .font_weight(FontWeight(500.0))
                        .child(labels.window_title.clone()),
                ),
        )
        .child(tab_strip(preview, typography, labels))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(BODY_GAP))
                .p(px(12.0))
                .child(connection_card(preview, typography, labels))
                .child(badge_row(preview, typography, labels)),
        )
}

/// One of the three title-bar dots.
fn window_dot(color: Hsl) -> Div {
    div()
        .flex_none()
        .size(px(WINDOW_DOT))
        .rounded_full()
        .bg(hsla(color, 1.0))
}

/// The strip with one active and one inactive tab.
fn tab_strip(
    preview: &PreviewColors,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let tab_size = typography.px(12.0);
    let tab_line = typography.px(16.0);
    div()
        .flex()
        .gap(px(4.0))
        .border_t(px(1.0))
        .border_b(px(1.0))
        .border_color(preview.border)
        .px(px(8.0))
        .py(px(8.0))
        .bg(preview.titlebar)
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(CONTROL_RADIUS))
                .bg(preview.tab_active)
                .text_color(preview.foreground)
                .child(
                    div()
                        .mx(px(5.0))
                        .h(px(TAB_STRIPE))
                        .bg(preview.tab_active_border),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(tab_size)
                        .line_height(tab_line)
                        .font_weight(FontWeight(500.0))
                        .child(labels.local_tab.clone()),
                ),
        )
        .child(
            div()
                .rounded(px(CONTROL_RADIUS))
                .bg(preview.tab_background)
                .text_color(preview.foreground)
                .opacity(0.8)
                .px(px(8.0))
                .py(px(4.0))
                .text_size(tab_size)
                .line_height(tab_line)
                .child(labels.ssh_tab.clone()),
        )
}

/// The settings card inside the window body, with its two buttons.
fn connection_card(
    preview: &PreviewColors,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let (title_size, title_line) = typography.sm();
    let (body_size, body_line) = typography.xs();
    div()
        .flex()
        .flex_col()
        .rounded(px(CARD_RADIUS))
        .border(px(1.0))
        .border_color(preview.border)
        .bg(preview.background)
        .p(px(12.0))
        .child(
            div()
                .text_size(title_size)
                .line_height(title_line)
                .font_weight(FontWeight(600.0))
                .text_color(preview.foreground)
                .child(labels.connection_settings.clone()),
        )
        .child(
            div()
                .mt(px(4.0))
                .text_size(body_size)
                .line_height(body_line)
                .text_color(preview.muted_foreground)
                .child(labels.connection_description.clone()),
        )
        .child(
            div()
                .flex()
                .gap(px(8.0))
                .mt(px(12.0))
                .child(preview_button(
                    &labels.connect,
                    preview.primary,
                    preview.primary_foreground,
                    typography,
                ))
                .child(preview_button(
                    &labels.cancel,
                    preview.secondary,
                    preview.secondary_foreground,
                    typography,
                )),
        )
}

/// One static button inside the miniature window.
fn preview_button(
    label: &str,
    background: Hsla,
    foreground: Hsla,
    typography: UiTypography,
) -> Div {
    let font_size = typography.px(12.0);
    let line_height = typography.px(16.0);
    div()
        .rounded(px(CONTROL_RADIUS))
        .bg(background)
        .text_color(foreground)
        .px(px(12.0))
        .py(px(6.0))
        .text_size(font_size)
        .line_height(line_height)
        .font_weight(FontWeight(500.0))
        .child(label.to_string())
}

/// The success, warning and destructive badges.
fn badge_row(
    preview: &PreviewColors,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let badges = [
        (&labels.success, preview.success, preview.success_foreground),
        (&labels.warning, preview.warning, preview.warning_foreground),
        (
            &labels.danger,
            preview.destructive,
            preview.destructive_foreground,
        ),
    ];
    let mut row = div().flex().gap(px(8.0));
    for (label, background, foreground) in badges {
        row = row.child(preview_badge(label, background, foreground, typography));
    }
    row
}

/// One status badge, the `grid-cols-3` cell of the reference preview.
fn preview_badge(label: &str, background: Hsla, foreground: Hsla, typography: UiTypography) -> Div {
    let font_size = typography.px(11.0);
    let line_height = typography.px(14.0);
    div()
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .bg(background)
        .text_color(foreground)
        .px(px(8.0))
        .py(px(8.0))
        .text_size(font_size)
        .line_height(line_height)
        .font_weight(FontWeight(500.0))
        .child(label.to_string())
}

/// The three-line terminal sample, drawn with the candidate palette.
fn terminal_sample(
    preview: &PreviewColors,
    palette: &PaletteText,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let text_size = typography.px(11.0);
    let line_height = typography.px(14.0);
    let background = palette_color(&palette.background, Hsl::new(220.0, 13.0, 12.0));
    let foreground = palette_color(&palette.foreground, Hsl::new(0.0, 0.0, 90.0));
    let cursor = palette_color(&palette.cursor, Hsl::new(0.0, 0.0, 90.0));
    let green = palette_color(&palette.green, Hsl::new(120.0, 60.0, 50.0));
    let blue = palette_color(&palette.blue, Hsl::new(220.0, 80.0, 70.0));
    let yellow = palette_color(&palette.yellow, Hsl::new(45.0, 80.0, 60.0));
    let cyan = palette_color(&palette.cyan, Hsl::new(185.0, 60.0, 60.0));
    let magenta = palette_color(&palette.magenta, Hsl::new(300.0, 60.0, 65.0));
    let run = |text: &str, color: Hsla, bold: bool| {
        let run = div().flex_none().text_color(color).child(text.to_string());
        if bold {
            run.font_weight(FontWeight(600.0))
        } else {
            run
        }
    };
    let sample_line = |children: Vec<Div>| {
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .whitespace_nowrap()
            .overflow_hidden()
            .text_size(text_size)
            .line_height(line_height)
            .children(children)
    };
    div()
        .flex()
        .flex_col()
        .rounded(px(SAMPLE_RADIUS))
        .border(px(1.0))
        .border_color(preview.border)
        .overflow_hidden()
        .font_family("monospace")
        .bg(background)
        .text_color(foreground)
        .child(
            div()
                .border_b(px(1.0))
                .border_color(preview.border)
                .px(px(12.0))
                .py(px(8.0))
                .text_color(cursor)
                .text_size(text_size)
                .line_height(line_height)
                .child("~/theme-lab"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(12.0))
                .child(sample_line(vec![
                    run("dev@tterm", green, true),
                    run(":", foreground, false),
                    run("~/Code", blue, true),
                    run("$ pnpm dev", foreground, false),
                ]))
                .child(sample_line(vec![
                    run("vite", yellow, true),
                    run(&format!(" {}", labels.ready_in), foreground, false),
                    run("312ms", cyan, false),
                ]))
                .child(sample_line(vec![run(&labels.updated, magenta, false)])),
        )
}

/// The three WCAG checks, each on its own card.
fn contrast_cards(
    colors: &ThemeColors,
    preview: &PreviewColors,
    typography: UiTypography,
    labels: &ThemeLivePreviewLabels,
) -> Div {
    let checks = [
        (
            CONTRAST_TEXT_ID,
            &labels.contrast_text,
            preview_contrast(&colors.background, &colors.foreground),
        ),
        (
            CONTRAST_PRIMARY_ID,
            &labels.contrast_primary,
            preview_contrast(&colors.primary, &colors.primary_foreground),
        ),
        (
            CONTRAST_CARD_ID,
            &labels.contrast_card,
            preview_contrast(&colors.card, &colors.card_foreground),
        ),
    ];
    let mut row = div().flex().gap(px(8.0));
    for (id, label, ratio) in checks {
        row = row.child(contrast_card(id, label, ratio, preview, typography));
    }
    row
}

/// One contrast card: its label, the formatted ratio and the pass level.
fn contrast_card(
    id: &'static str,
    label: &str,
    ratio: Option<f64>,
    preview: &PreviewColors,
    typography: UiTypography,
) -> Stateful<Div> {
    let level = ContrastLevel::classify(ratio);
    let label_size = typography.px(10.0);
    let label_line = typography.px(13.0);
    let ratio_size = typography.px(12.0);
    let ratio_line = typography.px(16.0);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_1()
        .flex_col()
        .items_center()
        .gap(px(2.0))
        .rounded(px(CARD_RADIUS))
        .border(px(1.0))
        .border_color(preview.border)
        .bg(preview.card)
        .px(px(8.0))
        .py(px(8.0))
        .child(
            div()
                .text_size(label_size)
                .line_height(label_line)
                .text_color(preview.muted_foreground)
                .child(label.to_string()),
        )
        .child(
            div()
                .text_size(ratio_size)
                .line_height(ratio_line)
                .font_weight(FontWeight(600.0))
                .text_color(preview.foreground)
                .child(format_contrast_ratio(ratio)),
        )
        .child(
            div()
                .text_size(label_size)
                .line_height(label_line)
                .font_weight(FontWeight(500.0))
                .text_color(level.color())
                .child(level.label()),
        )
}

#[cfg(test)]
mod tests;
