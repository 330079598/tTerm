//! The sample output the preview colors, and the field that replaces it.
//!
//! The preview compiles the set being edited against the live terminal
//! palette and matches every line, so a rule edit shows its effect before the
//! save reports back. An empty line keeps the line height a space gives it.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, div, px};
use tterm_core::i18n::keys;
use tterm_terminal::keyword_highlight::{HighlightSpan, compile_highlight_set, match_highlights};
use tterm_terminal_view::view::highlight::palette_to_highlight_palette;
use tterm_ui::components::icons::EYE;
use tterm_ui::components::input::{InputClearButton, InputOptions, input_with_clear};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::HighlightSetting;
use super::color_picker::{hex_color, palette_color};

pub(crate) const HIGHLIGHT_PREVIEW_SECTION_ID: &str = "settings-highlight-preview";
pub(crate) const HIGHLIGHT_PREVIEW_ID: &str = "highlight-preview";
pub(crate) const HIGHLIGHT_PREVIEW_SAMPLE_ID: &str = "highlight-preview-sample";
pub(crate) const HIGHLIGHT_PREVIEW_SAMPLE_CLEAR_ID: &str = "highlight-preview-sample-clear";

const LINE_HEIGHT: f32 = 18.0;

/// One run of a line: plain text, or a match with the colors the rule resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PreviewRun {
    pub(super) text: String,
    pub(super) foreground: Option<String>,
    pub(super) background: Option<String>,
}

impl HighlightSetting {
    /// Renders the preview section: the colored sample and the editable text.
    pub(super) fn preview_section(
        &mut self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let title = self.text(cx, keys::highlight::PREVIEW);
        let description = self.text(cx, keys::highlight::PREVIEW_DESC);
        let children = vec![
            self.preview_box(cx).into_any_element(),
            self.preview_sample_input(cx),
        ];
        let focus = self.preview_focus.clone();
        settings_section(
            SettingsSectionSpec {
                id: HIGHLIGHT_PREVIEW_SECTION_ID,
                icon: Some(EYE),
                title,
                description: Some(description),
                theme: self.theme,
                typography,
            },
            children,
        )
        .track_focus(&focus)
        .test_support()
    }

    /// The sample text inside the terminal's own colors.
    fn preview_box(&self, cx: &App) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let background = palette_color(self.terminal_palette.background);
        let foreground = palette_color(self.terminal_palette.foreground);
        let mut sample = div()
            .id(HIGHLIGHT_PREVIEW_ID)
            .debug_selector(|| HIGHLIGHT_PREVIEW_ID.to_string())
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .px(px(12.0))
            .py(px(8.0))
            .font_family("monospace")
            .text_size(px(12.0))
            .line_height(px(LINE_HEIGHT))
            .bg(background)
            .text_color(foreground);
        for line in self.preview_lines(cx) {
            let mut row = div().flex().min_h(px(LINE_HEIGHT));
            if line.is_empty() {
                row = row.child(" ");
            }
            for run in line {
                let mut span = div().flex_none().child(run.text);
                if let Some(color) = run.foreground.as_deref().and_then(hex_color) {
                    span = span.text_color(color);
                }
                if let Some(color) = run.background.as_deref().and_then(hex_color) {
                    span = span.bg(color);
                }
                row = row.child(span);
            }
            sample = sample.child(row);
        }
        sample.test_support()
    }

    /// The field the user replaces the sample with.
    fn preview_sample_input(&self, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let Some(input) = self.preview_input.clone() else {
            return div().into_any_element();
        };
        let clear_label = self.text(cx, keys::TAB_CLEAR);
        let filled = !input.read(cx).value().is_empty();
        let target = input.clone();
        let clear = filled.then(|| InputClearButton {
            id: HIGHLIGHT_PREVIEW_SAMPLE_CLEAR_ID,
            aria_label: clear_label,
            on_click: Box::new(cx.listener(move |_, _: &ClickEvent, window, cx| {
                target.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                });
                cx.notify();
            })),
        });
        input_with_clear(
            &input,
            InputOptions {
                theme: Some(self.theme),
                height: 32.0,
                ..InputOptions::default()
            },
            clear,
        )
        .id(gpui_kit::ElementId::Name(
            HIGHLIGHT_PREVIEW_SAMPLE_ID.into(),
        ))
        .debug_selector(|| HIGHLIGHT_PREVIEW_SAMPLE_ID.to_string())
        .font_family("monospace")
        .test_support()
        .into_any_element()
    }

    /// Every line of the sample, cut into plain and matched runs.
    fn preview_lines(&self, cx: &App) -> Vec<Vec<PreviewRun>> {
        let sample = self.preview_input.as_ref().map_or_else(
            || self.preview_sample(cx),
            |input| input.read(cx).value().to_string(),
        );
        let palette = palette_to_highlight_palette(&self.terminal_palette);
        let rules = compile_highlight_set(&self.editing_set(cx), &palette);
        sample
            .split('\n')
            .map(|line| pieces(line, &match_highlights(line, &rules)))
            .collect()
    }

    /// The preview spans as plain text and colors, for the page tests.
    #[cfg(test)]
    pub(super) fn preview_runs(&self, cx: &App) -> Vec<Vec<PreviewRun>> {
        self.preview_lines(cx)
    }
}

/// Cuts one line into the runs `spans` describe, whose offsets are UTF-16
/// code units as the matcher reports them.
fn pieces(text: &str, spans: &[HighlightSpan]) -> Vec<PreviewRun> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut runs = Vec::new();
    let mut position = 0;
    for span in spans {
        let start = span.start.min(units.len());
        let end = span.end.min(units.len());
        if start < position {
            continue;
        }
        if start > position {
            runs.push(PreviewRun {
                text: String::from_utf16_lossy(&units[position..start]),
                foreground: None,
                background: None,
            });
        }
        if end > start {
            runs.push(PreviewRun {
                text: String::from_utf16_lossy(&units[start..end]),
                foreground: span.foreground.clone(),
                background: span.background.clone(),
            });
        }
        position = end;
    }
    if position < units.len() {
        runs.push(PreviewRun {
            text: String::from_utf16_lossy(&units[position..]),
            foreground: None,
            background: None,
        });
    }
    runs
}
