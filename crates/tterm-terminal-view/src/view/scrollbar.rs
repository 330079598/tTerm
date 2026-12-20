//! Scrollbar geometry shared by the terminal element and pointer handling.

use tterm_terminal::palette::Rgba;

/// The minimum thumb size keeps a large scrollback usable on a short track.
const MIN_THUMB: f32 = 18.0;

/// The logical width of the vertical scrollbar track and thumb.
///
/// Painting and pointer input share it so the gutter a click can grab is the
/// same width the user sees.
pub const SCROLLBAR_WIDTH: f32 = 10.0;

/// The fixed, low-contrast gray behind the thumb.
///
/// The Tauri scrollbar uses the theme's muted gray at 30 percent opacity.
/// A neutral gray with alpha gives the same quiet presence on light and dark
/// terminal themes without borrowing an accent color.
pub const SCROLLBAR_TRACK: Rgba = Rgba::new(0x80, 0x80, 0x80, 46);

/// The fixed gray thumb.
///
/// It stays translucent so content underneath remains readable, and it does
/// not follow the cursor or ANSI palette, which can be a saturated accent.
pub const SCROLLBAR_THUMB: Rgba = Rgba::new(0x80, 0x80, 0x80, 150);

/// A vertical scrollbar's track and thumb in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarGeometry {
    /// Track height in logical pixels.
    pub track: f32,
    /// Thumb height in logical pixels.
    pub thumb: f32,
    /// Thumb top in logical pixels from the track origin.
    pub top: f32,
}

impl ScrollbarGeometry {
    /// Computes geometry from history lines, visible lines and display offset.
    pub fn new(track: f32, visible_lines: usize, history_size: usize, offset: usize) -> Self {
        let track = track.max(0.0);
        let visible = visible_lines.max(1) as f32;
        let total = (history_size as f32 + visible).max(visible);
        let thumb = (track * visible / total).clamp(MIN_THUMB.min(track), track);
        let travel = (track - thumb).max(0.0);
        let max_offset = history_size as f32;
        let fraction = if max_offset == 0.0 {
            0.0
        } else {
            (offset as f32 / max_offset).clamp(0.0, 1.0)
        };
        Self {
            track,
            thumb,
            top: travel * (1.0 - fraction),
        }
    }

    /// The track position of an absolute line among `total_lines`.
    ///
    /// The overview ruler and the thumb use the same track: zero is the
    /// oldest retained row and the newest row maps just before the bottom.
    pub fn line_fraction(&self, line: i64, total_lines: usize) -> Option<f32> {
        if line < 0 || usize::try_from(line).map_or(true, |line| line >= total_lines) {
            return None;
        }
        Some((self.track - 1.0).max(0.0) * line as f32 / total_lines as f32)
    }

    /// Reports whether `pointer_y` lands on the thumb.
    ///
    /// Both edges count as inside, so a press that lands exactly on the drawn
    /// boundary starts a drag instead of jumping the view.
    pub fn contains_thumb(&self, pointer_y: f32) -> bool {
        pointer_y >= self.top && pointer_y <= self.top + self.thumb
    }

    /// Converts a pointer position within the track to a display offset while
    /// keeping `grab_offset` under the pointer.
    ///
    /// `grab_offset` is the distance in logical pixels between the pointer and
    /// the thumb's top edge when the drag began. Holding it constant lets the
    /// thumb follow the pointer without jumping, and clamping it to the travel
    /// range makes the drag stop cleanly at offset `0` and at `history_size`.
    pub fn offset_at_grab(&self, pointer_y: f32, grab_offset: f32, history_size: usize) -> usize {
        let travel = (self.track - self.thumb).max(0.0);
        if travel == 0.0 || history_size == 0 {
            return 0;
        }
        let thumb_top = (pointer_y - grab_offset).clamp(0.0, travel);
        let fraction_from_bottom = 1.0 - thumb_top / travel;
        (fraction_from_bottom * history_size as f32).round() as usize
    }

    /// Converts a pointer position within the track to a display offset for a
    /// press that centers the thumb on the pointer.
    pub fn offset_at(&self, pointer_y: f32, history_size: usize) -> usize {
        self.offset_at_grab(pointer_y, self.thumb / 2.0, history_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_reaches_bottom_and_top_at_the_expected_offsets() {
        let top = ScrollbarGeometry::new(240.0, 24, 240, 240);
        let bottom = ScrollbarGeometry::new(240.0, 24, 240, 0);
        assert_eq!(top.top, 0.0);
        assert!((bottom.top - (bottom.track - bottom.thumb)).abs() < 1e-4);
    }

    #[test]
    fn drag_round_trips_through_offset() {
        let geometry = ScrollbarGeometry::new(300.0, 20, 180, 90);
        let center = geometry.top + geometry.thumb / 2.0;
        assert!((geometry.offset_at(center, 180) as i32 - 90).abs() <= 1);
    }

    #[test]
    fn contains_thumb_includes_both_drawn_edges() {
        let geometry = ScrollbarGeometry {
            track: 240.0,
            thumb: 40.0,
            top: 100.0,
        };
        assert!(geometry.contains_thumb(100.0), "the top edge is a hit");
        assert!(geometry.contains_thumb(120.0), "the interior is a hit");
        assert!(geometry.contains_thumb(140.0), "the bottom edge is a hit");
        assert!(!geometry.contains_thumb(99.5), "just above misses");
        assert!(!geometry.contains_thumb(140.5), "just below misses");
    }

    #[test]
    fn grabbing_the_thumb_edges_keeps_the_current_offset() {
        let geometry = ScrollbarGeometry::new(300.0, 20, 180, 90);
        let near_top = geometry.top + 1.0;
        let offset = geometry.offset_at_grab(near_top, near_top - geometry.top, 180);
        assert!(
            (offset as i32 - 90).abs() <= 1,
            "a grab near the top edge keeps the offset"
        );
        let near_bottom = geometry.top + geometry.thumb - 1.0;
        let offset = geometry.offset_at_grab(near_bottom, near_bottom - geometry.top, 180);
        assert!(
            (offset as i32 - 90).abs() <= 1,
            "a grab near the bottom edge keeps the offset"
        );
    }

    #[test]
    fn grab_tracks_cleanly_to_both_scroll_bounds() {
        let geometry = ScrollbarGeometry::new(300.0, 20, 180, 90);
        let grab_offset = geometry.thumb / 2.0;
        assert_eq!(geometry.offset_at_grab(0.0, grab_offset, 180), 180);
        assert_eq!(geometry.offset_at_grab(geometry.track, grab_offset, 180), 0);
    }

    #[test]
    fn empty_history_has_no_scroll() {
        let geometry = ScrollbarGeometry::new(300.0, 20, 0, 0);
        assert_eq!(geometry.thumb, 300.0);
        assert_eq!(geometry.offset_at(100.0, 0), 0);
    }

    #[test]
    fn line_fraction_runs_from_the_oldest_row_to_the_newest() {
        let geometry = ScrollbarGeometry::new(100.0, 10, 90, 0);
        assert_eq!(geometry.line_fraction(0, 100), Some(0.0));
        assert_eq!(geometry.line_fraction(-1, 100), None);
        assert_eq!(geometry.line_fraction(100, 0), None);
        assert_eq!(geometry.line_fraction(100, 100), None);
        let last = geometry.line_fraction(99, 100).expect("a retained line");
        assert!(last > 97.0 && last < 100.0, "the last row stays inside");
    }

    #[test]
    fn scrollbar_colors_are_neutral_and_translucent() {
        for color in [SCROLLBAR_TRACK, SCROLLBAR_THUMB] {
            assert_neutral_translucent(color);
        }
        assert_lower_alpha(SCROLLBAR_TRACK, SCROLLBAR_THUMB);
    }

    fn assert_neutral_translucent(color: Rgba) {
        assert_eq!(
            (color.r, color.g, color.b),
            (0x80, 0x80, 0x80),
            "the scrollbar stays gray instead of taking a theme accent"
        );
        assert!(color.a < 255, "the scrollbar stays translucent");
    }

    fn assert_lower_alpha(track: Rgba, thumb: Rgba) {
        assert!(track.a < thumb.a);
        assert!(thumb.a < 200);
    }
}
