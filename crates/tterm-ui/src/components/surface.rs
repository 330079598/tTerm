//! CSS colour quantization and non-overlapping background/border painting.

use crate::tokens::{color::Hsl, gpui::hsla, theme::Theme};
use gpui_kit::{
    BoxShadow, Div, Hsla, IntoElement, ParentElement, Pixels, Rgba, Size, Styled, canvas, div, px,
    quad,
};

/// CSS rasterizes translucent colours through an 8-bit premultiplied surface.
/// Quantize that surface before GPUI blends it, preserving a transparent fill.
pub fn css_color(color: Hsl, alpha: f32) -> gpui_kit::Hsla {
    let rgba = Rgba::from(hsla(color, 1.0));
    let alpha_byte = (alpha.clamp(0.0, 1.0) * 255.0).round();
    let channel = |value: f32| {
        if alpha_byte == 0.0 {
            0.0
        } else if alpha_byte == 255.0 {
            (value * 255.0).round() / 255.0
        } else {
            (value * alpha_byte).floor() / alpha_byte
        }
    };
    Rgba {
        r: channel(rgba.r),
        g: channel(rgba.g),
        b: channel(rgba.b),
        a: alpha_byte / 255.0,
    }
    .into()
}

/// CSS opacity uses an 8-bit group opacity; GPUI otherwise multiplies floats.
pub fn css_opacity(opacity: f32) -> f32 {
    (opacity.clamp(0.0, 1.0) * 255.0).floor() / 255.0
}

/// Composites an opaque colour at `opacity` over an opaque `backdrop`, the way
/// CSS `opacity` flattens an element group before blending it.
///
/// GPUI applies element opacity to every primitive separately, so a child
/// painted over its parent's fill lets that fill show through it. Components
/// whose disabled state overlaps opaque layers paint these precomposited
/// colours at full opacity instead.
pub fn css_group_color(color: Hsl, opacity: f32, backdrop: Hsl) -> gpui_kit::Hsla {
    let front = Rgba::from(hsla(color, 1.0));
    let back = Rgba::from(hsla(backdrop, 1.0));
    let alpha = css_opacity(opacity);
    let channel = |front: f32, back: f32| {
        let front = (front * 255.0).round();
        let back = (back * 255.0).round();
        (front * alpha + back * (1.0 - alpha)).round() / 255.0
    };
    Rgba {
        r: channel(front.r, back.r),
        g: channel(front.g, back.g),
        b: channel(front.b, back.b),
        a: 1.0,
    }
    .into()
}

/// Flattens a CSS alpha fill onto its opaque backdrop before adding a shadow.
/// GPUI shadows also paint beneath the box, so an unflattened fill would let
/// shadow ink change the interior colour. Preserve CSS premultiplied rounding.
pub fn css_backdrop_color(color: Hsl, alpha: f32, backdrop: Hsl) -> gpui_kit::Hsla {
    let front = Rgba::from(css_color(color, alpha));
    let back = Rgba::from(css_color(backdrop, 1.0));
    let channel = |front_channel: f32, back_channel: f32| {
        ((front_channel * front.a + back_channel * (1.0 - front.a)) * 255.0).round() / 255.0
    };
    Rgba {
        r: channel(front.r, back.r),
        g: channel(front.g, back.g),
        b: channel(front.b, back.b),
        a: 1.0,
    }
    .into()
}

/// Tailwind v4's `shadow-xs`: `0 1px 2px 0 rgb(0 0 0 / 0.05)`.
///
/// GPUI's blur radius is the Gaussian sigma while CSS's is twice the sigma,
/// so the CSS 2px blur becomes 1px. `opacity` is the element's CSS opacity,
/// which applies to its shadow as part of the same group.
pub fn shadow_xs(opacity: f32) -> BoxShadow {
    let color = Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.05 * css_opacity(opacity),
    };
    BoxShadow::new(px(0.0), px(1.0), color.into()).blur_radius(px(1.0))
}

/// Tailwind v4's `shadow-sm`: `0 1px 3px 0 rgb(0 0 0 / 0.1),
/// 0 1px 2px -1px rgb(0 0 0 / 0.1)`.
pub fn shadow_sm(opacity: f32) -> Vec<BoxShadow> {
    let alpha = 0.1 * css_opacity(opacity);
    vec![
        BoxShadow::new(px(0.0), px(1.0), gpui_kit::black().opacity(alpha)).blur_radius(px(1.5)),
        BoxShadow::new(px(0.0), px(1.0), gpui_kit::black().opacity(alpha))
            .blur_radius(px(1.0))
            .spread_radius(px(-1.0)),
    ]
}

/// CSS paints the offset above the outer ring. Both shadows stay hollow,
/// preserving a trigger's transparent centre and the parent's own backdrop.
pub fn offset_ring(
    background: gpui_kit::Hsla,
    ring: gpui_kit::Hsla,
    radius: f32,
    spreads: [f32; 2],
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for (color, outset) in [(ring, spreads[1]), (background, spreads[0])] {
                let mut clear = color;
                clear.a = 0.0;
                window.paint_quad(quad(
                    bounds.inset(px(-outset)),
                    px(spread_radius(radius, outset)),
                    clear,
                    px(outset),
                    color,
                    Default::default(),
                ));
            }
        },
    )
    .absolute()
    .inset_0()
}

/// Tailwind v4 `shadow-lg`: CSS blur radii 15/6px become GPUI sigma 7.5/3px.
pub fn shadow_lg() -> Vec<BoxShadow> {
    let black = css_color(Hsl::new(0.0, 0.0, 0.0), 0.1);
    // CSS's first listed shadow is on top; GPUI paints in slice order.
    vec![
        BoxShadow::new(px(0.0), px(4.0), black)
            .blur_radius(px(3.0))
            .spread_radius(px(-4.0)),
        BoxShadow::new(px(0.0), px(10.0), black)
            .blur_radius(px(7.5))
            .spread_radius(px(-3.0)),
    ]
}

/// Dimming scrim behind modal dialogs.
///
/// Using neutral black instead of `theme.colors.background` keeps the backdrop
/// visually distinct from the elevated modal card on both dark and light
/// themes, and naturally deepens when a nested dialog opens on top of another.
pub fn modal_scrim(theme: Theme) -> Hsla {
    let alpha = if theme.uses_dark_variant() {
        0.60
    } else {
        0.40
    };
    gpui_kit::black().opacity(alpha)
}

/// Elevated opaque card background for modal dialogs.
pub fn modal_surface(theme: Theme) -> Hsla {
    hsla(theme.colors.popover, 1.0)
}

/// Primary text colour on an elevated modal card.
pub fn modal_foreground(theme: Theme) -> Hsla {
    hsla(theme.colors.popover_foreground, 1.0)
}

/// Crisp outline border for a modal card, lifted away from its elevated fill
/// so the dialog silhouette stays legible across dark and light themes.
pub fn modal_border(theme: Theme, destructive: bool) -> Hsla {
    let colors = theme.colors;
    if destructive {
        return css_group_color(colors.destructive, 0.50, colors.popover);
    }
    let mut border = colors.border;
    if theme.uses_dark_variant() {
        border.lightness = border
            .lightness
            .max((colors.popover.lightness + 14.0).min(42.0));
    } else {
        border.lightness = border
            .lightness
            .min((colors.popover.lightness - 14.0).max(70.0));
    }
    hsla(border, 1.0)
}

/// Theme-aware elevation shadow for modal dialogs.
pub fn modal_shadow(theme: Theme) -> Vec<BoxShadow> {
    let (ambient, deep) = if theme.uses_dark_variant() {
        (0.36, 0.55)
    } else {
        (0.10, 0.22)
    };
    vec![
        BoxShadow::new(px(0.0), px(4.0), gpui_kit::black().opacity(ambient))
            .blur_radius(px(6.0))
            .spread_radius(px(-1.0)),
        BoxShadow::new(px(0.0), px(16.0), gpui_kit::black().opacity(deep))
            .blur_radius(px(20.0))
            .spread_radius(px(-4.0)),
    ]
}

/// Subtle hover fill for a modal's corner close button.
pub fn modal_close_hover(theme: Theme) -> Hsla {
    let alpha = if theme.uses_dark_variant() {
        0.10
    } else {
        0.08
    };
    hsla(theme.colors.foreground, alpha)
}

/// Recessed surface fill for code blocks, textareas and preview wells nested
/// inside an elevated modal card so they keep contrast on both dark and light
/// themes.
pub fn modal_recessed_surface(theme: Theme) -> Hsla {
    if theme.uses_dark_variant() {
        hsla(theme.colors.background, 0.90)
    } else {
        hsla(theme.colors.muted, 0.70)
    }
}

/// Soft tinted backing for the warning icon badge in destructive dialog headers.
pub fn modal_destructive_badge_bg(theme: Theme) -> Hsla {
    hsla(theme.colors.destructive, 0.15)
}

/// Minimum margin reserved around modal cards on each edge of the viewport.
pub const MODAL_VIEWPORT_GUTTER: f32 = 16.0;

/// Maximum viewport fraction a relative-sized modal may occupy horizontally.
pub const MODAL_MAX_WIDTH_RATIO: f32 = 0.92;

/// Maximum viewport fraction a relative-sized modal may occupy vertically.
pub const MODAL_MAX_HEIGHT_RATIO: f32 = 0.88;

/// Clamps a modal's preferred width to fit inside the viewport with gutters.
pub fn modal_width(viewport: Size<Pixels>, preferred: f32) -> Pixels {
    let available = (f32::from(viewport.width) - MODAL_VIEWPORT_GUTTER * 2.0).max(0.0);
    px(preferred.min(available))
}

/// Clamps a modal's preferred maximum height to fit inside the viewport with
/// gutters, preventing tall cards from clipping on short or split windows.
pub fn modal_max_height(viewport: Size<Pixels>, preferred_max: f32) -> Pixels {
    let available = (f32::from(viewport.height) - MODAL_VIEWPORT_GUTTER * 2.0).max(0.0);
    px(preferred_max.min(available))
}

/// Computes responsive `(width, height)` for a large workspace modal (such as
/// Command Library or Log Library) that expands to fill available space up to
/// `(max_width, max_height)` while staying inside the viewport on small windows.
pub fn modal_panel_size(
    viewport: Size<Pixels>,
    max_width: f32,
    max_height: f32,
    gutter: f32,
) -> (Pixels, Pixels) {
    let width = (f32::from(viewport.width) - gutter * 2.0)
        .max(0.0)
        .min(max_width);
    let height = (f32::from(viewport.height) - gutter * 2.0)
        .max(0.0)
        .min(max_height);
    (px(width), px(height))
}

/// Centres a modal card inside a viewport-bounded flex frame with standard
/// gutters. The card keeps its preferred dimensions on normal windows and
/// shrinks cleanly inside the viewport on narrow or short windows.
pub fn modal_viewport_frame(child: impl IntoElement) -> Div {
    div()
        .size_full()
        .p(px(MODAL_VIEWPORT_GUTTER))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .max_w_full()
                .max_h_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(child),
        )
}

/// The outer corner radius of a CSS spread shadow (CSS Backgrounds 3, 6.1.1):
/// corners grow by the spread, and small radii stay sharper.
pub fn spread_radius(radius: f32, spread: f32) -> f32 {
    if spread > 0.0 && radius < spread {
        radius + spread * (1.0 + (radius / spread - 1.0).powi(3))
    } else {
        radius + spread
    }
}

/// Paints the fill inside the border so GPUI's per-primitive opacity cannot
/// blend a disabled border over an already translucent fill a second time.
///
/// `width` must be the parent's border width: absolute children start at the
/// parent's padding box, and the border box is recovered from it. `radius` is
/// the parent's border-box corner radius.
pub fn surface(
    background: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    width: f32,
    radius: f32,
    ring: Option<(gpui_kit::Hsla, f32)>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // Absolute children start at the parent's padding box.
            let bounds = bounds.inset(px(-width));
            if let Some((ring, spread)) = ring {
                // CSS outer shadows exclude the border box, including when
                // the button fill is transparent. Keep both AA edges separate.
                // GPUI interpolates straight RGB as well as alpha at the inner
                // edge; retain the border RGB in the zero-alpha fill to avoid
                // multiplying coverage into the colour a second time.
                let mut clear_ring = ring;
                clear_ring.a = 0.0;
                window.paint_quad(quad(
                    bounds.inset(px(-spread)),
                    px(spread_radius(radius, spread)),
                    clear_ring,
                    px(spread),
                    ring,
                    Default::default(),
                ));
            }
            window.paint_quad(quad(
                bounds.inset(px(width)),
                px((radius - width).max(0.0)),
                background,
                px(0.0),
                gpui_kit::transparent_black(),
                Default::default(),
            ));
            if width > 0.0 {
                window.paint_quad(quad(
                    bounds,
                    px(radius),
                    gpui_kit::transparent_black(),
                    px(width),
                    border,
                    Default::default(),
                ));
            }
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::button::{ButtonSize, ButtonState, Variant, button, style};
    use crate::tokens::palette::{DARK, LIGHT};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ParentElement, Render, TestAppContext, div};

    #[test]
    fn modal_tokens_separate_surface_border_and_scrim_for_dark_and_light() {
        assert!(modal_scrim(DARK).a > modal_scrim(LIGHT).a);
        assert_eq!(modal_surface(DARK), hsla(DARK.colors.popover, 1.0));
        assert_eq!(
            modal_foreground(DARK),
            hsla(DARK.colors.popover_foreground, 1.0)
        );
        assert!(modal_border(DARK, false).l > modal_surface(DARK).l);
        assert!(modal_border(LIGHT, false).l < modal_surface(LIGHT).l);
        assert_ne!(modal_border(DARK, true), modal_border(DARK, false));
        assert_eq!(modal_shadow(DARK).len(), 2);
        assert!(modal_shadow(DARK)[1].color.a > modal_shadow(LIGHT)[1].color.a);
        assert!(modal_recessed_surface(DARK).l < modal_surface(DARK).l);
        assert!(modal_recessed_surface(LIGHT).l < modal_surface(LIGHT).l);
        assert_eq!(
            modal_destructive_badge_bg(DARK),
            hsla(DARK.colors.destructive, 0.15)
        );
    }

    #[test]
    fn modal_sizing_clamps_to_viewport_on_small_windows_and_respects_caps() {
        let large = gpui_kit::size(px(1600.0), px(1000.0));
        assert_eq!(modal_width(large, 512.0), px(512.0));
        assert_eq!(modal_max_height(large, 640.0), px(640.0));
        assert_eq!(
            modal_panel_size(large, 1160.0, 820.0, 24.0),
            (px(1160.0), px(820.0))
        );

        let small = gpui_kit::size(px(400.0), px(320.0));
        assert_eq!(modal_width(small, 512.0), px(368.0));
        assert_eq!(modal_max_height(small, 640.0), px(288.0));
        assert_eq!(
            modal_panel_size(small, 1160.0, 820.0, 24.0),
            (px(352.0), px(272.0))
        );

        let tiny = gpui_kit::size(px(10.0), px(10.0));
        assert_eq!(modal_width(tiny, 512.0), px(0.0));
        assert_eq!(modal_max_height(tiny, 640.0), px(0.0));
        assert_eq!(
            modal_panel_size(tiny, 1160.0, 820.0, 24.0),
            (px(0.0), px(0.0))
        );
    }

    struct ResponsiveModalProbe {
        card_bounds: std::rc::Rc<std::cell::Cell<Option<gpui_kit::Bounds<Pixels>>>>,
    }

    impl Render for ResponsiveModalProbe {
        fn render(
            &mut self,
            _window: &mut gpui_kit::Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let bounds_slot = self.card_bounds.clone();
            modal_viewport_frame(
                div()
                    .max_w_full()
                    .max_h_full()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_children_prepainted(move |bounds, _, _| {
                        if let Some(first) = bounds.first() {
                            bounds_slot.set(Some(*first));
                        }
                    })
                    .child(
                        div()
                            .w(px(576.0))
                            .max_w_full()
                            .min_w_0()
                            .max_h(px(680.0))
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(div().h(px(500.0))),
                    ),
            )
        }
    }

    #[gpui_kit::test]
    fn nested_modal_card_shrinks_within_padded_overlay_on_small_viewport(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let card_bounds = std::rc::Rc::new(std::cell::Cell::new(None));
        let probe_bounds = card_bounds.clone();
        let (_, visual) = cx.add_window_view(|_, _| ResponsiveModalProbe {
            card_bounds: probe_bounds,
        });
        visual.simulate_resize(gpui_kit::size(px(1000.0), px(800.0)));
        visual.update(|window, cx| window.render_frame(cx));
        let large = card_bounds.get().expect("large bounds");
        assert_eq!(large.size.width, px(576.0));
        assert_eq!(large.size.height, px(500.0));

        visual.simulate_resize(gpui_kit::size(px(400.0), px(360.0)));
        visual.update(|window, cx| window.render_frame(cx));
        let small = card_bounds.get().expect("small bounds");
        assert_eq!(small.size.width, px(368.0));
        assert!(small.size.height <= px(328.0));
    }

    #[test]
    fn translucent_fill_is_flattened_before_shadow_paint() {
        let rgba = Rgba::from(css_backdrop_color(
            DARK.colors.input,
            0.3,
            DARK.colors.background,
        ));
        let bytes = [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.0).round() as u8);
        assert_eq!(bytes, [37, 38, 42, 255]);
        assert_eq!(
            css_backdrop_color(DARK.colors.input, 0.0, DARK.colors.background),
            css_color(DARK.colors.background, 1.0)
        );
    }

    #[test]
    fn shadow_sm_converts_css_blur_to_sigma_and_group_opacity() {
        let shadows = shadow_sm(0.5);
        assert_eq!(shadows.len(), 2);
        assert_eq!(shadows[0].blur_radius, px(1.5));
        assert_eq!(shadows[1].blur_radius, px(1.0));
        assert_eq!(shadows[1].spread_radius, px(-1.0));
        for shadow in shadows {
            assert_eq!(shadow.offset.y, px(1.0));
            assert!((shadow.color.a - 0.1 * css_opacity(0.5)).abs() < 0.00001);
        }
    }

    #[test]
    fn large_shadow_halves_css_blur_without_changing_offsets_or_spreads() {
        let shadows = shadow_lg();
        assert_eq!(shadows.len(), 2);
        for (shadow, (y, sigma, spread)) in
            shadows.iter().zip([(4.0, 3.0, -4.0), (10.0, 7.5, -3.0)])
        {
            assert_eq!(shadow.offset, gpui_kit::point(px(0.0), px(y)));
            assert_eq!(shadow.blur_radius, px(sigma));
            assert_eq!(shadow.spread_radius, px(spread));
            assert_eq!(shadow.color, css_color(Hsl::new(0.0, 0.0, 0.0), 0.1));
        }
    }

    struct FocusedButton(Variant);

    impl Render for FocusedButton {
        fn render(
            &mut self,
            _window: &mut gpui_kit::Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            div().p(px(20.0)).child(button(
                "focus-surface",
                "",
                self.0,
                ButtonSize::Default,
                ButtonState {
                    focused: true,
                    ..ButtonState::default()
                },
                DARK,
            ))
        }
    }

    #[gpui_kit::test]
    fn outer_ring_stays_hollow_for_transparent_and_translucent_buttons(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for variant in [Variant::Ghost, Variant::Outline] {
            let computed = style(
                variant,
                ButtonSize::Default,
                ButtonState {
                    focused: true,
                    ..ButtonState::default()
                },
                DARK,
            );
            assert!(computed.background_alpha < 1.0);
            let (_, visual) = cx.add_window_view(|_, _| FocusedButton(variant));
            visual.update(|window, cx| {
                window.render_frame(cx);
                let ring_color = css_color(computed.ring.expect("focused ring"), 0.5);
                let quads = window.painted_quads();
                let ring = quads
                    .iter()
                    .find(|quad| quad.border_color == ring_color)
                    .expect("painted ring border");
                let scale = window.scale_factor();
                let mut clear_ring = ring_color;
                clear_ring.a = 0.0;
                assert_eq!(ring.background, clear_ring.into());
                assert_eq!(ring.border_widths.top.as_f32(), 3.0 * scale);
                assert_eq!(ring.border_widths.left, ring.border_widths.top);
                assert_eq!(ring.border_widths.right, ring.border_widths.top);
                assert_eq!(ring.border_widths.bottom, ring.border_widths.top);
                assert_eq!(ring.corner_radii.top_left.as_f32(), 9.0 * scale);
                // The ring hole is exactly the button border box: its centre
                // never contains ring paint, regardless of the fill's alpha.
                assert_eq!(ring.bounds.origin.x.as_f32(), 17.0 * scale);
                assert_eq!(ring.bounds.origin.y.as_f32(), 17.0 * scale);
                assert_eq!(
                    ring.bounds.size.height.as_f32(),
                    (computed.height + 6.0) * scale
                );
                assert_eq!(
                    ring.corner_radii.top_left.as_f32() - ring.border_widths.top.as_f32(),
                    6.0 * scale
                );
            });
        }
    }
}
