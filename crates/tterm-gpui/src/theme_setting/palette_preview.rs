//! The shared palette preview: key swatches and a realistic terminal sample.
//!
//! The Appearance page's cards, the library browser's detail panel and, later,
//! the theme editor and importer all draw the same sample, so one theme looks
//! the same wherever it is offered. The sample mirrors the reference
//! `TerminalPalettePreview` lines: a prompt, a coloured `ls`, a `git diff`,
//! and a warning and an error line.

use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, Hsla, div, px};
use tterm_terminal::theme::{PaletteText, color_to_hex, parse_hsl};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

/// React's `border-white/10` on every swatch.
const SWATCH_BORDER: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 1.0,
    a: 0.1,
};
/// `size-2.5` and `size-3` for the compact and full dots.
const COMPACT_DOT: f32 = 10.0;
const FULL_DOT: f32 = 12.0;
/// `size-4` and `size-5` for the background square.
const COMPACT_BACKGROUND: f32 = 16.0;
const FULL_BACKGROUND: f32 = 20.0;
/// The sample's padding and the gap between its colour rows.
const SAMPLE_PADDING: f32 = 12.0;
const SAMPLE_RADIUS: f32 = 6.0;
/// The block cursor at the end of the sample.
const CURSOR_WIDTH: f32 = 7.0;

/// The sample command path, as the reference preview writes it.
const SAMPLE_DIR: &str = "~/Code/rust/tTerm";

/// The drawing colour of one palette entry, with a fallback for a value the
/// catalog left empty.
pub(crate) fn palette_color(value: &str, fallback: Hsl) -> Hsla {
    color_to_hex(value)
        .and_then(|hex| gpui_kit::Rgba::try_from(hex.as_str()).ok())
        .map_or_else(|| hsla(fallback, 1.0), Hsla::from)
}

/// The interface colour of a saved HSL string.
pub(crate) fn hsl_color(value: &str) -> Hsl {
    parse_hsl(value).map_or(Hsl::new(0.0, 0.0, 0.0), |color| {
        Hsl::new(color.h as f32, color.s as f32, color.l as f32)
    })
}

/// `ThemePreviewSwatches`: the background, text, cursor and selection marks,
/// then the eight ANSI colours and their bright pair.
pub(crate) fn theme_preview_swatches(palette: &PaletteText, compact: bool) -> Div {
    let dot = if compact { COMPACT_DOT } else { FULL_DOT };
    let background = if compact {
        COMPACT_BACKGROUND
    } else {
        FULL_BACKGROUND
    };
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(swatch(&palette.background, background, 2.0, false))
                .child(swatch(&palette.foreground, dot, dot, true))
                .child(swatch(&palette.cursor, dot, dot, true))
                .child(swatch(&palette.selection_background, dot, dot, true)),
        )
        .child(dot_row(
            [
                &palette.black,
                &palette.red,
                &palette.green,
                &palette.yellow,
                &palette.blue,
                &palette.magenta,
                &palette.cyan,
                &palette.white,
            ],
            dot,
        ))
        .child(dot_row(
            [
                &palette.bright_black,
                &palette.bright_red,
                &palette.bright_green,
                &palette.bright_yellow,
                &palette.bright_blue,
                &palette.bright_magenta,
                &palette.bright_cyan,
                &palette.bright_white,
            ],
            dot,
        ))
}

/// One swatch square or dot; `size` is both its width and height.
fn swatch(value: &str, size: f32, radius: f32, round: bool) -> Div {
    let color = palette_color(value, Hsl::new(0.0, 0.0, 0.0));
    let mark = div()
        .flex_none()
        .w(px(size))
        .h(px(size))
        .border(px(1.0))
        .border_color(SWATCH_BORDER)
        .bg(color);
    if round {
        mark.rounded_full()
    } else {
        mark.rounded(px(radius))
    }
}

/// One row of ANSI dots.
fn dot_row(colors: [&String; 8], size: f32) -> Div {
    let mut row = div().flex().items_center().flex_wrap().gap(px(4.0));
    for value in colors {
        row = row.child(swatch(value, size, size, true));
    }
    row
}

/// `TerminalPalettePreview`: sample output in the theme's own ANSI colours.
pub(crate) fn terminal_palette_preview(palette: &PaletteText, typography: UiTypography) -> Div {
    let text_size = typography.px(11.0);
    let line_height = typography.px(14.0);
    let background = palette_color(&palette.background, Hsl::new(220.0, 13.0, 12.0));
    let mut sample = div()
        .flex()
        .flex_none()
        .flex_col()
        .p(px(SAMPLE_PADDING))
        .rounded(px(SAMPLE_RADIUS))
        .overflow_hidden()
        .bg(background);
    for row in sample_rows(palette) {
        sample = sample.child(
            div()
                .flex()
                .items_center()
                .h(line_height)
                .gap(px(4.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_size(text_size)
                .line_height(line_height)
                .children(row),
        );
    }
    sample
}

/// The sample lines, each a list of coloured spans.
fn sample_rows(palette: &PaletteText) -> Vec<Vec<Div>> {
    let foreground = palette_color(&palette.foreground, Hsl::new(0.0, 0.0, 90.0));
    let muted = palette_color(&palette.bright_black, Hsl::new(0.0, 0.0, 50.0));
    let red = palette_color(&palette.red, Hsl::new(0.0, 70.0, 55.0));
    let green = palette_color(&palette.green, Hsl::new(120.0, 60.0, 50.0));
    let yellow = palette_color(&palette.yellow, Hsl::new(45.0, 80.0, 60.0));
    let magenta = palette_color(&palette.magenta, Hsl::new(300.0, 60.0, 65.0));
    let cyan = palette_color(&palette.cyan, Hsl::new(185.0, 60.0, 60.0));
    let bright_green = palette_color(&palette.bright_green, Hsl::new(120.0, 70.0, 70.0));
    let bright_blue = palette_color(&palette.bright_blue, Hsl::new(220.0, 80.0, 70.0));
    let bright_cyan = palette_color(&palette.bright_cyan, Hsl::new(185.0, 70.0, 70.0));
    let mut rows = vec![
        prompt_row(bright_green, foreground, bright_blue, magenta),
        vec![span("$ ls --color=always", foreground, false)],
        vec![
            span("src", bright_blue, true),
            span("  src-tauri", bright_blue, true),
            span("  deploy.sh", bright_green, true),
            span("  theme-link", cyan, false),
            span("  README.md  Cargo.toml", foreground, false),
        ],
        vec![span(
            "$ git diff --color=always -- src/components/ThemeEditor.tsx",
            foreground,
            false,
        )],
        vec![span(
            "diff --git a/src/components/ThemeEditor.tsx b/src/components/ThemeEditor.tsx",
            muted,
            true,
        )],
        vec![span("index 9f3c2aa..c7bd441 100644", muted, false)],
        vec![span("--- a/src/components/ThemeEditor.tsx", red, false)],
        vec![span("+++ b/src/components/ThemeEditor.tsx", green, false)],
        vec![span("@@ -124,2 +124,3 @@", bright_cyan, false)],
        vec![span("-const warning = \"#f6c177\"", red, false)],
        vec![span("+const warning = \"#ffd27a\"", green, false)],
        vec![span("+const prompt = \"dev@tterm-preview\"", green, false)],
        vec![
            span("warning", yellow, true),
            span(
                " Host key changed for dev-box; verify the fingerprint before reconnecting.",
                foreground,
                false,
            ),
        ],
        vec![
            span("error", red, true),
            span(" Permission denied (publickey).", foreground, false),
        ],
    ];
    let mut last = prompt_row(bright_green, foreground, bright_blue, magenta);
    last.push(cursor_block(palette));
    rows.push(last);
    rows
}

/// The prompt the sample starts and ends with.
fn prompt_row(user: Hsla, foreground: Hsla, path: Hsla, branch: Hsla) -> Vec<Div> {
    vec![
        span("dev@tterm-preview", user, true),
        span(":", foreground, false),
        span(SAMPLE_DIR, path, true),
        span(" (theme-lab)", branch, false),
    ]
}

/// The final prompt's block cursor.
fn cursor_block(palette: &PaletteText) -> Div {
    div()
        .flex_none()
        .w(px(CURSOR_WIDTH))
        .h(px(11.0))
        .bg(palette_color(&palette.cursor, Hsl::new(0.0, 0.0, 90.0)))
}

/// One coloured run of sample text.
fn span(text: impl Into<String>, color: Hsla, bold: bool) -> Div {
    let run = div().flex_none().text_color(color).child(text.into());
    if bold {
        run.font_weight(FontWeight(600.0))
    } else {
        run
    }
}
