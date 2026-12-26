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

/// Projected `gpui-component` palette derived from one tTerm interface theme.
struct ToolkitColors {
    mode: ThemeMode,
    background: gpui_kit::Hsla,
    foreground: gpui_kit::Hsla,
    popover: gpui_kit::Hsla,
    popover_foreground: gpui_kit::Hsla,
    primary: gpui_kit::Hsla,
    primary_foreground: gpui_kit::Hsla,
    secondary: gpui_kit::Hsla,
    secondary_foreground: gpui_kit::Hsla,
    muted: gpui_kit::Hsla,
    muted_foreground: gpui_kit::Hsla,
    accent: gpui_kit::Hsla,
    accent_foreground: gpui_kit::Hsla,
    danger: gpui_kit::Hsla,
    danger_foreground: gpui_kit::Hsla,
    success: gpui_kit::Hsla,
    success_foreground: gpui_kit::Hsla,
    warning: gpui_kit::Hsla,
    warning_foreground: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    input: gpui_kit::Hsla,
    ring: gpui_kit::Hsla,
    list: gpui_kit::Hsla,
    list_hover: gpui_kit::Hsla,
    list_active: gpui_kit::Hsla,
    list_active_border: gpui_kit::Hsla,
    caret: gpui_kit::Hsla,
    selection: gpui_kit::Hsla,
    scrollbar: gpui_kit::Hsla,
    scrollbar_thumb: gpui_kit::Hsla,
    scrollbar_thumb_hover: gpui_kit::Hsla,
    scrollbar_mode: gpui_kit::component::scroll::ScrollbarMode,
}

impl ToolkitColors {
    fn from_theme(theme: Theme) -> Self {
        let mode = if theme.uses_dark_variant() {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let colors = theme.colors;
        let background = hsla(colors.background, 1.0);
        let popover = hsla(colors.popover, 1.0);
        let primary = hsla(colors.primary, 1.0);
        Self {
            mode,
            background,
            foreground: hsla(colors.foreground, 1.0),
            popover,
            popover_foreground: hsla(colors.popover_foreground, 1.0),
            primary,
            primary_foreground: hsla(colors.primary_foreground, 1.0),
            secondary: hsla(colors.secondary, 1.0),
            secondary_foreground: hsla(colors.secondary_foreground, 1.0),
            muted: hsla(colors.muted, 1.0),
            muted_foreground: hsla(colors.muted_foreground, 1.0),
            accent: hsla(colors.accent, 1.0),
            accent_foreground: hsla(colors.accent_foreground, 1.0),
            danger: hsla(colors.destructive, 1.0),
            danger_foreground: hsla(colors.destructive_foreground, 1.0),
            success: hsla(colors.success, 1.0),
            success_foreground: hsla(colors.success_foreground, 1.0),
            warning: hsla(colors.warning, 1.0),
            warning_foreground: hsla(colors.warning_foreground, 1.0),
            border: hsla(colors.border, 1.0),
            input: hsla(colors.input, 1.0),
            ring: hsla(colors.ring, 1.0),
            list: popover,
            list_hover: hsla(colors.accent, 0.6),
            list_active: background.blend(primary.opacity(0.1)),
            list_active_border: background.blend(primary.opacity(0.6)),
            caret: caret_color(theme),
            selection: hsla(colors.primary, 0.3),
            // The track stays transparent so the thumb overlays content without a
            // painted rail cutting through borders or nested surfaces.
            scrollbar: gpui_kit::transparent_black(),
            scrollbar_thumb: hsla(colors.muted_foreground, 0.38),
            scrollbar_thumb_hover: hsla(colors.muted_foreground, 0.65),
            scrollbar_mode: gpui_kit::component::scroll::ScrollbarMode::Always,
        }
    }

    fn matches(&self, current: &ToolkitTheme) -> bool {
        let colors = &current.colors;
        current.mode == self.mode
            && colors.background == self.background
            && colors.foreground == self.foreground
            && colors.popover == self.popover
            && colors.popover_foreground == self.popover_foreground
            && colors.primary == self.primary
            && colors.primary_foreground == self.primary_foreground
            && colors.secondary == self.secondary
            && colors.secondary_foreground == self.secondary_foreground
            && colors.muted == self.muted
            && colors.muted_foreground == self.muted_foreground
            && colors.accent == self.accent
            && colors.accent_foreground == self.accent_foreground
            && colors.danger == self.danger
            && colors.danger_foreground == self.danger_foreground
            && colors.success == self.success
            && colors.success_foreground == self.success_foreground
            && colors.warning == self.warning
            && colors.warning_foreground == self.warning_foreground
            && colors.border == self.border
            && colors.input == self.input
            && colors.ring == self.ring
            && colors.list == self.list
            && colors.list_even == self.list
            && colors.list_head == self.list
            && colors.list_hover == self.list_hover
            && colors.list_active == self.list_active
            && colors.list_active_border == self.list_active_border
            && colors.caret == self.caret
            && colors.selection == self.selection
            && colors.scrollbar == self.scrollbar
            && colors.scrollbar_thumb == self.scrollbar_thumb
            && colors.scrollbar_thumb_hover == self.scrollbar_thumb_hover
            && current.scrollbar_mode == self.scrollbar_mode
    }

    fn apply(&self, toolkit: &mut ToolkitTheme) {
        toolkit.colors.background = self.background;
        toolkit.colors.foreground = self.foreground;
        toolkit.colors.popover = self.popover;
        toolkit.colors.popover_foreground = self.popover_foreground;
        toolkit.colors.primary = self.primary;
        toolkit.colors.primary_foreground = self.primary_foreground;
        toolkit.colors.secondary = self.secondary;
        toolkit.colors.secondary_foreground = self.secondary_foreground;
        toolkit.colors.muted = self.muted;
        toolkit.colors.muted_foreground = self.muted_foreground;
        toolkit.colors.accent = self.accent;
        toolkit.colors.accent_foreground = self.accent_foreground;
        toolkit.colors.danger = self.danger;
        toolkit.colors.danger_foreground = self.danger_foreground;
        toolkit.colors.success = self.success;
        toolkit.colors.success_foreground = self.success_foreground;
        toolkit.colors.warning = self.warning;
        toolkit.colors.warning_foreground = self.warning_foreground;
        toolkit.colors.border = self.border;
        toolkit.colors.input = self.input;
        toolkit.colors.ring = self.ring;
        toolkit.colors.list = self.list;
        toolkit.colors.list_even = self.list;
        toolkit.colors.list_head = self.list;
        toolkit.colors.list_hover = self.list_hover;
        toolkit.colors.list_active = self.list_active;
        toolkit.colors.list_active_border = self.list_active_border;
        toolkit.colors.caret = self.caret;
        toolkit.colors.selection = self.selection;
        toolkit.colors.scrollbar = self.scrollbar;
        toolkit.colors.scrollbar_thumb = self.scrollbar_thumb;
        toolkit.colors.scrollbar_thumb_hover = self.scrollbar_thumb_hover;
        toolkit.scrollbar_mode = self.scrollbar_mode;
    }
}

/// Projects the active tTerm interface theme onto `gpui-component`'s global
/// theme so toolkit-owned elements (dropdown menus, popovers, tooltips,
/// inputs, scrollbars) match the window's palette instead of staying on the
/// built-in light or dark defaults installed by `gpui_kit::init`.
pub fn sync_toolkit_theme(theme: Theme, cx: &mut gpui_kit::App) {
    if !cx.has_global::<ToolkitTheme>() {
        return;
    }
    let target = ToolkitColors::from_theme(theme);
    if target.matches(ToolkitTheme::global(cx)) {
        return;
    }
    if ToolkitTheme::global(cx).mode != target.mode {
        ToolkitTheme::change(target.mode, None, cx);
    }
    ToolkitTheme::update(cx, |toolkit| target.apply(toolkit));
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
            (
                theme.mode,
                theme.colors.caret,
                theme.colors.selection,
                theme.colors.popover,
                theme.colors.popover_foreground,
                theme.colors.accent,
                theme.colors.accent_foreground,
                theme.colors.list,
                theme.tokens.popover.color,
                theme.tokens.accent.color,
            )
        });
        assert_eq!(ocean.0, ThemeMode::Dark);
        assert!(
            ocean.1.l >= 0.96,
            "ocean caret should be near-white: {:?}",
            ocean.1
        );
        assert_eq!(ocean.2, hsla(OCEAN.colors.primary, 0.3));
        assert_eq!(ocean.3, hsla(OCEAN.colors.popover, 1.0));
        assert_eq!(ocean.4, hsla(OCEAN.colors.popover_foreground, 1.0));
        assert_eq!(ocean.5, hsla(OCEAN.colors.accent, 1.0));
        assert_eq!(ocean.6, hsla(OCEAN.colors.accent_foreground, 1.0));
        assert_eq!(ocean.7, hsla(OCEAN.colors.popover, 1.0));
        assert_eq!(ocean.8, hsla(OCEAN.colors.popover, 1.0));
        assert_eq!(ocean.9, hsla(OCEAN.colors.accent, 1.0));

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
