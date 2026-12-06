//! How many system notifications no one has looked at yet, shown on the app
//! icon. macOS and the Linux docks that follow Unity's LauncherEntry API take
//! the number itself. Windows has no count for an app installed without a package
//! identity, so the count is drawn here and it goes on the taskbar button as an
//! overlay, the way chat apps show theirs. The tray icon gains a red dot as
//! well, since a window closed to the tray has no taskbar button to carry it.

use serde::Deserialize;

/// An overlay for the Windows taskbar button, as RGBA rows from the top.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OverlayImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl OverlayImage {
    fn check(self) -> Result<Self, String> {
        let expected = u64::from(self.width) * u64::from(self.height) * 4;
        if self.width == 0 || self.rgba.len() as u64 != expected {
            return Err(format!(
                "The notification count image is {} bytes, not {expected} for {}x{}",
                self.rgba.len(),
                self.width,
                self.height
            ));
        }
        Ok(self)
    }
}

/// The overlay's side in pixels; Windows scales it with the display.
const BADGE_SIZE: u32 = 32;

/// The overlay's red, the same as the dot on the tray icon.
const BADGE_COLOR: [u8; 3] = [0xE8, 0x11, 0x23];

/// The digits as 5x7 bitmaps, the top row first, `1` being a lit pixel.
const DIGIT_ROWS: [&[&str]; 10] = [
    &[
        "01110", "10001", "10011", "10101", "11001", "10001", "01110",
    ],
    &[
        "00100", "01100", "00100", "00100", "00100", "00100", "01110",
    ],
    &[
        "01110", "10001", "00001", "00010", "00100", "01000", "11111",
    ],
    &[
        "11111", "00010", "00100", "00010", "00001", "10001", "01110",
    ],
    &[
        "00010", "00110", "01010", "10010", "11111", "00010", "00010",
    ],
    &[
        "11111", "10000", "11110", "00001", "00001", "10001", "01110",
    ],
    &[
        "00110", "01000", "10000", "11110", "10001", "10001", "01110",
    ],
    &[
        "11111", "00001", "00010", "00100", "01000", "01000", "01000",
    ],
    &[
        "01110", "10001", "10001", "01110", "10001", "10001", "01110",
    ],
    &[
        "01110", "10001", "10001", "01111", "00001", "00010", "01100",
    ],
];

/// The plus of `99+` as a 3x5 bitmap, so three glyphs still fit the overlay.
const PLUS_ROWS: &[&str] = &["010", "010", "111", "010", "010"];

/// The count as the overlay shows it: the number itself up to 99, then `99+`.
pub fn badge_label(count: u32) -> String {
    if count > 99 {
        "99+".to_owned()
    } else {
        count.to_string()
    }
}

/// A crisp red disc with the unseen count in white, or `None` when there is
/// nothing to show.
///
/// Windows takes only a picture for the taskbar button, and the GPUI client has
/// no Canvas2D, so the digits come from a 5x7 bitmap font embedded here.
pub fn render_badge_overlay(count: u32) -> Option<OverlayImage> {
    if count == 0 {
        return None;
    }
    let label = badge_label(count);
    let layout = layout_label(&label, BADGE_SIZE);
    let mut rgba = vec![0_u8; (BADGE_SIZE * BADGE_SIZE * 4) as usize];
    for y in 0..BADGE_SIZE {
        for x in 0..BADGE_SIZE {
            let alpha = circle_alpha(x, y, BADGE_SIZE);
            if alpha == 0 {
                continue;
            }
            // A digit pixel only shows where the disc is solid, so the edge
            // keeps its curve.
            let white = alpha == 255 && layout.as_ref().is_some_and(|layout| layout.covers(x, y));
            let color = if white { [255, 255, 255] } else { BADGE_COLOR };
            let index = ((y * BADGE_SIZE + x) * 4) as usize;
            rgba[index] = color[0];
            rgba[index + 1] = color[1];
            rgba[index + 2] = color[2];
            rgba[index + 3] = alpha;
        }
    }
    Some(OverlayImage {
        rgba,
        width: BADGE_SIZE,
        height: BADGE_SIZE,
    })
}

/// How much of pixel `(x, y)` the disc covers, from 0 to 255, with a half-pixel
/// feather so the edge reads as a circle rather than a staircase.
fn circle_alpha(x: u32, y: u32, size: u32) -> u8 {
    let radius = size as f32 / 2.0;
    let dx = x as f32 + 0.5 - radius;
    let dy = y as f32 + 0.5 - radius;
    let distance = (dx * dx + dy * dy).sqrt();
    let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
    (coverage * 255.0).round() as u8
}

/// One bitmap glyph placed in the overlay.
struct PlacedGlyph {
    left: u32,
    top: u32,
    rows: &'static [&'static str],
    scale: u32,
}

/// The glyphs of a label, placed.
struct BadgeLayout {
    glyphs: Vec<PlacedGlyph>,
}

impl BadgeLayout {
    /// Whether the label lights the pixel at `(x, y)`.
    fn covers(&self, x: u32, y: u32) -> bool {
        self.glyphs.iter().any(|glyph| glyph.covers(x, y))
    }
}

impl PlacedGlyph {
    /// Whether the pixel at `(x, y)` is one of this glyph's lit bits.
    fn covers(&self, x: u32, y: u32) -> bool {
        let (Some(column), Some(row)) = (
            x.checked_sub(self.left).map(|dx| dx / self.scale),
            y.checked_sub(self.top).map(|dy| dy / self.scale),
        ) else {
            return false;
        };
        self.rows
            .get(row as usize)
            .and_then(|bits| bits.as_bytes().get(column as usize))
            == Some(&b'1')
    }
}

/// The rows of the glyph for `character`, or `None` when the font has none.
fn glyph_rows(character: char) -> Option<&'static [&'static str]> {
    if character == '+' {
        return Some(PLUS_ROWS);
    }
    let digit = character.to_digit(10)? as usize;
    DIGIT_ROWS.get(digit).copied()
}

/// Places every glyph of `label` on a disc of `size` pixels, at the largest
/// whole scaling that fits with a one-pixel margin.
fn layout_label(label: &str, size: u32) -> Option<BadgeLayout> {
    let glyphs: Vec<&'static [&'static str]> =
        label.chars().map(glyph_rows).collect::<Option<Vec<_>>>()?;
    let gaps = glyphs.len().saturating_sub(1) as u32;
    for scale in (1..=2).rev() {
        let gap = scale;
        let mut width = gap * gaps;
        for rows in &glyphs {
            width += glyph_width(rows)? * scale;
        }
        if width + 2 > size {
            continue;
        }
        let mut left = (size - width) / 2;
        let mut placed = Vec::with_capacity(glyphs.len());
        for rows in &glyphs {
            let height = rows.len() as u32 * scale;
            placed.push(PlacedGlyph {
                left,
                top: (size - height) / 2,
                rows,
                scale,
            });
            left += glyph_width(rows)? * scale + gap;
        }
        return Some(BadgeLayout { glyphs: placed });
    }
    None
}

/// The width of a glyph's bitmap in pixels.
fn glyph_width(rows: &'static [&'static str]) -> Option<u32> {
    rows.first().map(|row| row.len() as u32)
}

/// Shows `count` on the app icon, or takes it off at zero. `overlay` is the
/// count drawn for the Windows taskbar; other systems ignore it.
pub async fn set_unseen(
    window: &dyn tterm_platform::window::MainWindow,
    badge: &dyn tterm_platform::notifications::AppBadge,
    count: u32,
    overlay: Option<OverlayImage>,
) -> Result<(), String> {
    let overlay = overlay.map(OverlayImage::check).transpose()?;
    let _ = window.set_attention(count > 0);
    let overlay = overlay.map(|image| tterm_platform::notifications::RgbaImage {
        rgba: image.rgba,
        width: image.width,
        height: image.height,
    });
    badge.set_unseen(count, overlay).await
}
/// Restores a taskbar overlay after the main window is shown again.
pub fn restore(badge: &dyn tterm_platform::notifications::AppBadge) {
    if let Err(error) = badge.restore() {
        eprintln!("{error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(image: &OverlayImage, x: u32, y: u32) -> [u8; 4] {
        let index = ((y * image.width + x) * 4) as usize;
        [
            image.rgba[index],
            image.rgba[index + 1],
            image.rgba[index + 2],
            image.rgba[index + 3],
        ]
    }

    fn pixels(image: &OverlayImage) -> impl Iterator<Item = [u8; 4]> + '_ {
        image.rgba.as_chunks::<4>().0.iter().copied()
    }

    #[test]
    fn overlay_must_hold_every_pixel() {
        let image = |len, width, height| OverlayImage {
            rgba: vec![0; len],
            width,
            height,
        };
        assert!(image(16 * 16 * 4, 16, 16).check().is_ok());
        assert!(image(16 * 16 * 4 - 1, 16, 16).check().is_err());
        assert!(image(0, 0, 0).check().is_err());
    }

    #[test]
    fn a_count_of_zero_draws_nothing() {
        assert_eq!(render_badge_overlay(0), None);
    }

    #[test]
    fn a_single_digit_draws_a_red_disc_with_white_digits() {
        let image = render_badge_overlay(1).expect("an overlay");
        assert_eq!((image.width, image.height), (32, 32));
        assert_eq!(image.rgba.len(), 32 * 32 * 4);
        // The center row holds the digit, above it the disc stays red, and
        // the corners stay clear so the icon is a circle.
        assert_eq!(pixel(&image, 16, 16), [255, 255, 255, 255]);
        assert_eq!(pixel(&image, 16, 4), [0xE8, 0x11, 0x23, 255]);
        assert_eq!(pixel(&image, 0, 0)[3], 0);
        assert_eq!(pixel(&image, 31, 31)[3], 0);
        let lit = pixels(&image).filter(|pixel| pixel[3] > 0);
        assert!(lit.count() > 32 * 32 / 2, "the disc covers most of the box");
        assert!(
            pixels(&image).any(|pixel| pixel == [255, 255, 255, 255]),
            "the digit is drawn in white"
        );
    }

    #[test]
    fn a_count_past_ninety_nine_draws_the_capped_label() {
        assert_eq!(badge_label(99), "99");
        assert_eq!(badge_label(100), "99+");
        assert_eq!(badge_label(105), "99+");
        let image = render_badge_overlay(105).expect("an overlay");
        assert_eq!((image.width, image.height), (32, 32));
        assert_eq!(image.rgba.len(), 32 * 32 * 4);
        assert!(pixels(&image).any(|pixel| pixel[3] > 0));
        assert!(pixels(&image).any(|pixel| pixel[3] == 0));
        // Three glyphs still fit inside the disc, so nothing is clipped away.
        let solid = pixels(&image)
            .filter(|pixel| *pixel == [255, 255, 255, 255])
            .count();
        assert!(solid > 0, "the 99+ label is drawn");
    }

    #[test]
    fn the_label_is_wide_but_never_leaves_the_disc() {
        let layout = layout_label("99+", BADGE_SIZE).expect("a layout");
        assert!(layout.glyphs.iter().all(|glyph| glyph.scale == 2));
        for glyph in &layout.glyphs {
            let width = glyph_width(glyph.rows).expect("glyph width") * glyph.scale;
            assert!(glyph.left + width <= BADGE_SIZE);
        }
        assert!(layout_label("abc", BADGE_SIZE).is_none());
    }
}
