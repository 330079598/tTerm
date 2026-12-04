//! The interface scale applied to text, as the stylesheet's
//! `applyUiScalePercent` applies it.
//!
//! A page asks for type metrics through this type instead of multiplying rems
//! itself, so every page scales from the same clamped percentage and a change
//! to the scale cannot drift between them.

use super::font_size::FontSize;
use super::gpui::type_metrics;
use super::type_scale::{TEXT_BASE, TEXT_LG, TEXT_SM, TEXT_XL, TEXT_XS};
use gpui_kit::Pixels;

/// The root font size the stylesheet's rem values resolve against.
const ROOT_PIXELS: f32 = 16.0;

/// The percentages the settings slider offers, from 80% to 200%.
const MIN_SCALE: u16 = 80;
const MAX_SCALE: u16 = 200;

/// The interface scale, clamped to the range the settings page allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiTypography {
    scale_percent: u16,
}

impl UiTypography {
    /// Builds the metrics for `scale_percent`, clamped to 80% through 200%.
    pub fn for_scale(scale_percent: u16) -> Self {
        Self {
            scale_percent: scale_percent.clamp(MIN_SCALE, MAX_SCALE),
        }
    }

    /// The percentage every metric of this scale multiplies by.
    pub fn scale_percent(self) -> u16 {
        self.scale_percent
    }

    /// `--text-xs`, whose line height the stylesheet also declares.
    pub fn xs(self) -> (Pixels, Pixels) {
        self.metrics(TEXT_XS)
    }

    /// `--text-sm`.
    pub fn sm(self) -> (Pixels, Pixels) {
        self.metrics(TEXT_SM)
    }

    /// `--text-base`.
    pub fn base(self) -> (Pixels, Pixels) {
        self.metrics(TEXT_BASE)
    }

    /// `--text-lg`.
    pub fn lg(self) -> (Pixels, Pixels) {
        self.metrics(TEXT_LG)
    }

    /// `--text-xl`.
    pub fn xl(self) -> (Pixels, Pixels) {
        self.metrics(TEXT_XL)
    }

    /// The 13 px body text of the terminal's own chrome, at 1.4 line spacing.
    ///
    /// It is not a `--text-*` step: the stylesheet writes it in pixels, so the
    /// scale multiplies the pixels directly.
    pub fn body(self) -> (Pixels, Pixels) {
        let font_size = 13.0 * f32::from(self.scale_percent) / 100.0;
        (Pixels::from(font_size), Pixels::from(font_size * 1.4))
    }

    /// Scales an arbitrary text size, or a line height, from 100% pixels.
    pub fn px(self, base_px: f32) -> Pixels {
        Pixels::from(base_px * f32::from(self.scale_percent) / 100.0)
    }

    fn metrics(self, size: FontSize) -> (Pixels, Pixels) {
        type_metrics(size, ROOT_PIXELS, f32::from(self.scale_percent))
    }
}

impl Default for UiTypography {
    fn default() -> Self {
        Self::for_scale(100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 0.0001,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn unscaled_metrics_match_the_stylesheet() {
        let typography = UiTypography::default();
        assert_eq!(typography.scale_percent(), 100);
        for ((size, line_height), (expected_size, expected_line)) in [
            (typography.xs(), (12.0, 13.8)),
            (typography.sm(), (14.0, 16.8)),
            (typography.base(), (16.0, 20.0)),
            (typography.lg(), (18.0, 22.5)),
            (typography.xl(), (20.0, 25.0)),
            (typography.body(), (13.0, 18.2)),
        ] {
            assert_close(f32::from(size), expected_size);
            assert_close(f32::from(line_height), expected_line);
        }
        assert_close(f32::from(typography.px(8.0)), 8.0);
    }

    #[test]
    fn scaling_multiplies_every_metric() {
        let typography = UiTypography::for_scale(150);
        for ((size, line_height), (expected_size, expected_line)) in [
            (typography.xs(), (18.0, 20.7)),
            (typography.sm(), (21.0, 25.2)),
            (typography.base(), (24.0, 30.0)),
            (typography.lg(), (27.0, 33.75)),
            (typography.xl(), (30.0, 37.5)),
            (typography.body(), (19.5, 27.3)),
        ] {
            assert_close(f32::from(size), expected_size);
            assert_close(f32::from(line_height), expected_line);
        }
        assert_close(f32::from(typography.px(8.0)), 12.0);
    }

    #[test]
    fn the_scale_is_clamped_to_the_settings_range() {
        assert_eq!(UiTypography::for_scale(0).scale_percent(), MIN_SCALE);
        assert_eq!(UiTypography::for_scale(79).scale_percent(), MIN_SCALE);
        assert_eq!(UiTypography::for_scale(80).scale_percent(), 80);
        assert_eq!(UiTypography::for_scale(200).scale_percent(), MAX_SCALE);
        assert_eq!(UiTypography::for_scale(201).scale_percent(), MAX_SCALE);
        assert_eq!(UiTypography::for_scale(u16::MAX).scale_percent(), MAX_SCALE);
        assert_close(f32::from(UiTypography::for_scale(0).body().0), 13.0 * 0.8);
    }
}
