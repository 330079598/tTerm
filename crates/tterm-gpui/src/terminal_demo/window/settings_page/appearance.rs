//! The Appearance page body, in the order the reference page shows it.
//!
//! The body stacks one section per concern: the theme, the interface scale and
//! window backdrop, the tab strip and the split panes. Each editor renders
//! itself, so this module only decides the order and the gap between them.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, IntoElement, div, px};

use super::SettingsPage;

/// The gap the reference page leaves between two sections.
const SECTION_GAP: f32 = 24.0;

/// Renders the Appearance tab: the theme section first, then the interface and
/// window groups, the tab strip and the split panes below it.
pub(super) fn render(page: &mut SettingsPage, cx: &mut Context<SettingsPage>) -> Div {
    let mut body = div().flex().flex_col().child(
        page.theme_setting
            .update(cx, |setting, cx| setting.section(cx)),
    );
    // The theme library replaces the presets with its own panel, so the
    // remaining groups wait until the user leaves the library.
    if !page.theme_setting.read(cx).library_open() {
        body = body
            .child(spaced(
                page.window_appearance
                    .update(cx, |setting, cx| setting.section(cx)),
            ))
            .child(spaced(
                page.tab_appearance
                    .update(cx, |setting, cx| setting.section(cx)),
            ))
            .child(spaced(
                page.pane_appearance
                    .update(cx, |setting, cx| setting.section(cx)),
            ));
    }
    body
}

/// One section below the gap the reference page leaves above it.
fn spaced(child: impl IntoElement) -> Div {
    div().mt(px(SECTION_GAP)).child(child)
}

impl SettingsPage {
    /// The interface scale every label of the page follows.
    pub(super) fn ui_scale_percent(&self, cx: &App) -> u16 {
        self.config.read(cx).config().ui_scale_percent
    }
}
