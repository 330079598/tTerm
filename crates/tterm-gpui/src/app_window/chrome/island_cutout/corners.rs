//! The ground inside the four corners of a rectangular cutout.

use gpui_kit::{Bounds, Hsla, Pixels, Window, fill, point, px, size};

use super::CardOpacity;

/// The card's rounded quad supplies `coverage * card` in premultiplied
/// color. Source-over multiplies the ground by `1 - coverage * card.a`.
/// Cancel that factor so the ground contributes exactly `(1 - coverage) *
/// ground` in the same blend, even when a TUI chooses its own cell RGB.
fn ground_weight(coverage: f32, alpha: f32) -> f32 {
    if coverage >= 1.0 {
        return 0.0;
    }
    (1.0 - coverage) / (1.0 - coverage * alpha)
}

/// Match GPUI's one-device-pixel transition at a rounded quad's outer edge.
/// Only the transition needs individual pixels. Each row's fully exposed
/// ground is one run and the card interior needs no ground at all.
fn corner_runs(radius: f32, mut emit: impl FnMut(u32, u32, u32, f32)) {
    let extent = radius.ceil() as u32;
    for y in 0..extent {
        let dy = (radius - y as f32 - 0.5).max(0.0);
        let mut exposed = 0;
        for x in 0..extent {
            let dx = (radius - x as f32 - 0.5).max(0.0);
            let coverage = radius + 0.5 - (dx * dx + dy * dy).sqrt();
            if coverage >= 1.0 {
                break;
            }
            if coverage <= 0.0 {
                exposed += 1;
            } else {
                emit(x, y, 1, coverage);
            }
        }
        if exposed > 0 {
            emit(0, y, exposed, 0.0);
        }
    }
}

/// Mirror a single quarter circle around the snapped card, so all four
/// corners use the same samples even at fractional display scales.
pub(super) fn paint(
    window: &mut Window,
    card: Bounds<Pixels>,
    radius: f32,
    ground: Hsla,
    opacity: CardOpacity,
) {
    let scale = window.scale_factor();
    let radius = radius
        .min(card.size.width.as_f32() * 0.5)
        .min(card.size.height.as_f32() * 0.5);
    let pixel = px(1.0 / scale);
    corner_runs(radius * scale, |x, y, width, coverage| {
        let offset = pixel * x as f32;
        let row = pixel * y as f32;
        let size = size(pixel * width as f32, pixel);
        for (top, alpha) in [
            (card.top() + row, opacity.top),
            (card.bottom() - row - pixel, opacity.bottom),
        ] {
            let color = ground.opacity(ground_weight(coverage, alpha));
            for left in [card.left() + offset, card.right() - offset - size.width] {
                window.paint_quad(fill(Bounds::new(point(left, top), size), color));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_blend_interpolates_both_alpha_and_premultiplied_color() {
        for alpha in [0., 0.3, 128. / 255., 217. / 255., 0.95, 1.] {
            let ground = (1. + alpha) * 0.5;
            for i in 0..=256 {
                let coverage = i as f32 / 256.;
                let source = coverage * alpha;
                let destination = ground * ground_weight(coverage, alpha);
                assert!((0.0..=ground).contains(&destination));
                let over = |fg: f32, bg: f32| fg * source + bg * destination * (1. - source);
                let expected =
                    |fg: f32, bg: f32| fg * alpha * coverage + bg * ground * (1. - coverage);
                for (fg, bg) in [(1., 1.), (0.7, 0.1), (0.1, 0.9)] {
                    assert!((over(fg, bg) - expected(fg, bg)).abs() < 1e-6);
                }
            }
        }
    }

    #[test]
    fn runs_cover_the_exterior_and_edge_once_at_each_scale() {
        for radius in [0_f32, 0.5, 3.5, 8., 10., 11.2, 12., 16., 24.] {
            let n = radius.ceil() as usize;
            let mut pixels = vec![None; n * n];
            corner_runs(radius, |x, y, width, coverage| {
                assert!((0.0..1.0).contains(&coverage));
                for col in x..x + width {
                    let pixel = &mut pixels[y as usize * n + col as usize];
                    assert!(pixel.replace(coverage).is_none(), "runs overlap");
                }
            });
            for (i, pixel) in pixels.iter().enumerate() {
                let dx = (radius - (i % n) as f32 - 0.5).max(0.);
                let dy = (radius - (i / n) as f32 - 0.5).max(0.);
                let expected = (radius + 0.5 - dx.hypot(dy)).clamp(0., 1.);
                assert!((pixel.unwrap_or(1.) - expected).abs() < 1e-5);
            }
        }
    }
}
