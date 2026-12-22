//! The interface toolkit of the GPUI client: design tokens and components.
//!
//! `crates/tterm-ui/tokens.json` is the source of the design tokens, and the constants
//! under [`tokens`] are generated from it. GPUI conversions live under [`tokens::gpui`]
//! and receive interface scale and alpha at each call site.

pub mod components;
pub mod tokens;

use gpui_kit::component::theme::{Theme as ToolkitTheme, ThemeMode};
use tokens::color::Hsl;
use tokens::gpui::hsla;
use tokens::theme::Theme;

/// Initializes toolkit behavior after `gpui_kit::init` and whenever app bindings are rebuilt.
/// Keep this explicit: a per-entity lazy marker cannot track a cleared keymap.
pub fn init(cx: &mut gpui_kit::App) {
    components::color_swatches::init(cx);
    components::context_menu::init(cx);
}

/// High-contrast input caret colour for `theme`.
///
/// A 1 px caret reads dimmer than body text of the same colour, so dark themes
/// lift it to near-white while light themes keep it near-black.
pub fn caret_color(theme: Theme) -> gpui_kit::Hsla {
    let foreground = theme.colors.foreground;
    if theme.uses_dark_variant() {
        hsla(
            Hsl::new(
                foreground.hue,
                foreground.saturation.min(15.0),
                foreground.lightness.max(98.0),
            ),
            1.0,
        )
    } else {
        hsla(
            Hsl::new(
                foreground.hue,
                foreground.saturation,
                foreground.lightness.min(12.0),
            ),
            1.0,
        )
    }
}

/// Projects the active tTerm interface theme onto `gpui-component`'s global
/// theme so toolkit-owned input elements (caret, selection, placeholders,
/// scrollbars) match the window's palette instead of staying on the default
/// light theme installed by `gpui_kit::init`.
pub fn sync_toolkit_theme(theme: Theme, cx: &mut gpui_kit::App) {
    if !cx.has_global::<ToolkitTheme>() {
        return;
    }
    let mode = if theme.uses_dark_variant() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let colors = theme.colors;
    let background = hsla(colors.background, 1.0);
    let foreground = hsla(colors.foreground, 1.0);
    let muted_foreground = hsla(colors.muted_foreground, 1.0);
    let border = hsla(colors.border, 1.0);
    let input = hsla(colors.input, 1.0);
    let ring = hsla(colors.ring, 1.0);
    let primary = hsla(colors.primary, 1.0);
    let caret = caret_color(theme);
    let selection = hsla(colors.primary, 0.3);
    // The track stays transparent so the thumb overlays content without a
    // painted rail cutting through borders or nested surfaces.
    let scrollbar = gpui_kit::transparent_black();
    let scrollbar_thumb = hsla(colors.muted_foreground, 0.38);
    let scrollbar_thumb_hover = hsla(colors.muted_foreground, 0.65);
    let scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always;

    {
        let current = ToolkitTheme::global(cx);
        if current.mode == mode
            && current.colors.background == background
            && current.colors.foreground == foreground
            && current.colors.muted_foreground == muted_foreground
            && current.colors.border == border
            && current.colors.input == input
            && current.colors.ring == ring
            && current.colors.primary == primary
            && current.colors.caret == caret
            && current.colors.selection == selection
            && current.colors.scrollbar == scrollbar
            && current.colors.scrollbar_thumb == scrollbar_thumb
            && current.colors.scrollbar_thumb_hover == scrollbar_thumb_hover
            && current.scrollbar_mode == scrollbar_mode
        {
            return;
        }
    }

    if ToolkitTheme::global(cx).mode != mode {
        ToolkitTheme::change(mode, None, cx);
    }
    ToolkitTheme::update(cx, |toolkit| {
        toolkit.colors.background = background;
        toolkit.colors.foreground = foreground;
        toolkit.colors.muted_foreground = muted_foreground;
        toolkit.colors.border = border;
        toolkit.colors.input = input;
        toolkit.colors.ring = ring;
        toolkit.colors.primary = primary;
        toolkit.colors.caret = caret;
        toolkit.colors.selection = selection;
        toolkit.colors.scrollbar = scrollbar;
        toolkit.colors.scrollbar_thumb = scrollbar_thumb;
        toolkit.colors.scrollbar_thumb_hover = scrollbar_thumb_hover;
        toolkit.scrollbar_mode = scrollbar_mode;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::palette::{DARK, LIGHT, OCEAN};
    use gpui_kit::TestAppContext;
    use gpui_kit::component::scroll::ScrollbarMode;

    #[gpui_kit::test]
    fn sync_toolkit_theme_updates_mode_and_high_contrast_caret(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);

        // `gpui_kit::init` defaults to Light with a near-black caret.
        let initial = cx.read(|cx| {
            let theme = ToolkitTheme::global(cx);
            (theme.mode, theme.colors.caret)
        });
        assert_eq!(initial.0, ThemeMode::Light);

        cx.update(|cx| sync_toolkit_theme(DARK, cx));
        let dark = cx.read(|cx| {
            let theme = ToolkitTheme::global(cx);
            let base = gpui_kit::base::Theme::global(cx);
            (
                theme.mode,
                theme.colors.caret,
                theme.colors.selection,
                theme.colors.muted_foreground,
                theme.colors.scrollbar,
                theme.colors.scrollbar_thumb,
                theme.colors.scrollbar_thumb_hover,
                theme.scrollbar_mode,
                base.scrollbar.mode(),
            )
        });
        assert_eq!(dark.0, ThemeMode::Dark);
        assert!(
            dark.1.l >= 0.96,
            "dark caret should be near-white: {:?}",
            dark.1
        );
        assert_eq!(dark.2, hsla(DARK.colors.primary, 0.3));
        assert_eq!(dark.3, hsla(DARK.colors.muted_foreground, 1.0));
        assert_eq!(dark.4, gpui_kit::transparent_black());
        assert_eq!(dark.5, hsla(DARK.colors.muted_foreground, 0.38));
        assert_eq!(dark.6, hsla(DARK.colors.muted_foreground, 0.65));
        assert_eq!(dark.7, ScrollbarMode::Always);
        assert_eq!(dark.8, ScrollbarMode::Always);

        cx.update(|cx| sync_toolkit_theme(OCEAN, cx));
        let ocean = cx.read(|cx| {
            let theme = ToolkitTheme::global(cx);
            (theme.mode, theme.colors.caret, theme.colors.selection)
        });
        assert_eq!(ocean.0, ThemeMode::Dark);
        assert!(
            ocean.1.l >= 0.96,
            "ocean caret should be near-white: {:?}",
            ocean.1
        );
        assert_eq!(ocean.2, hsla(OCEAN.colors.primary, 0.3));

        cx.update(|cx| sync_toolkit_theme(LIGHT, cx));
        let light = cx.read(|cx| {
            let theme = ToolkitTheme::global(cx);
            (
                theme.mode,
                theme.colors.caret,
                theme.colors.selection,
                theme.colors.scrollbar_thumb,
                theme.colors.scrollbar_thumb_hover,
                theme.scrollbar_mode,
                gpui_kit::base::Theme::global(cx).scrollbar.mode(),
            )
        });
        assert_eq!(light.0, ThemeMode::Light);
        assert!(
            light.1.l <= 0.15,
            "light caret should be near-black: {:?}",
            light.1
        );
        assert_eq!(light.2, hsla(LIGHT.colors.primary, 0.3));
        assert_eq!(light.3, hsla(LIGHT.colors.muted_foreground, 0.38));
        assert_eq!(light.4, hsla(LIGHT.colors.muted_foreground, 0.65));
        assert_eq!(light.5, ScrollbarMode::Always);
        assert_eq!(light.6, ScrollbarMode::Always);
    }

    #[derive(Clone)]
    struct FixedScrollbarHandle;

    impl gpui_kit::base::ScrollbarHandle for FixedScrollbarHandle {
        fn viewport_bounds(&self) -> gpui_kit::Bounds<gpui_kit::Pixels> {
            gpui_kit::Bounds::new(
                gpui_kit::Point::default(),
                gpui_kit::size(gpui_kit::px(100.0), gpui_kit::px(100.0)),
            )
        }

        fn offset(&self) -> gpui_kit::Point<gpui_kit::Pixels> {
            gpui_kit::Point::default()
        }

        fn set_offset(&self, _: gpui_kit::Point<gpui_kit::Pixels>) {}

        fn content_size(&self) -> gpui_kit::Size<gpui_kit::Pixels> {
            gpui_kit::size(gpui_kit::px(100.0), gpui_kit::px(400.0))
        }
    }

    struct ScrollbarProbe;

    impl gpui_kit::Render for ScrollbarProbe {
        fn render(
            &mut self,
            _: &mut gpui_kit::Window,
            _: &mut gpui_kit::Context<Self>,
        ) -> impl gpui_kit::IntoElement {
            use gpui_kit::{ParentElement as _, Styled as _};
            gpui_kit::div()
                .relative()
                .size(gpui_kit::px(100.0))
                .child(gpui_kit::base::Scrollbar::vertical(&FixedScrollbarHandle))
        }
    }

    #[gpui_kit::test]
    fn sync_toolkit_theme_projects_scrollbar_colors_onto_base_theme(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| sync_toolkit_theme(DARK, cx));
        let (_, visual) = cx.add_window_view(|_, _| ScrollbarProbe);
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let expected_thumb = gpui_kit::Background::from(hsla(DARK.colors.muted_foreground, 0.38));
        let quads = visual.update(|window, _| window.painted_quads());
        assert!(
            quads.iter().any(|quad| quad.background == expected_thumb),
            "the base scrollbar thumb must use the projected tTerm color"
        );

        visual.simulate_mouse_move(
            gpui_kit::point(gpui_kit::px(93.0), gpui_kit::px(20.0)),
            None,
            gpui_kit::Modifiers::default(),
        );
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let expected_hover = gpui_kit::Background::from(hsla(DARK.colors.muted_foreground, 0.65));
        let quads = visual.update(|window, _| window.painted_quads());
        assert!(
            quads.iter().any(|quad| quad.background == expected_hover),
            "hovering the base scrollbar thumb must use the projected hover color"
        );
    }
}
