//! IME composition stays view-local and anchored independently of TUI output.

mod drawn_cursor;

use super::{
    font::{CellGeometry, FontSet},
    style::hsla,
};
use gpui_kit::{
    App, Bounds, Hsla, Pixels, Point, ShapedLine, TextAlign, TextRun, UnderlineStyle, Window, fill,
    point, px, size,
};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use tterm_terminal::grid::GridPoint;
use tterm_terminal::palette::{Rgba, TerminalPalette};
use tterm_terminal::snapshot::{CursorUpdate, Snapshot};
use tterm_terminal::terminal::Terminal;

/// A short cursor hide is treated as an intermediate TUI repaint.
pub(super) const TRANSIENT_HIDE: Duration = Duration::from_millis(500);

/// Transient text and the cursor history needed before a composition starts.
#[derive(Default)]
pub(super) struct Composition {
    pub text: String,
    pub selected: Range<usize>,
    pub anchor: Option<GridPoint>,
    pub last_visible: Option<GridPoint>,
    pub hidden_since: Option<Instant>,
    pub resting: GridPoint,
    drawn: drawn_cursor::DrawnCursor,
    /// Whether the platform input method must leave text input alone.
    ///
    /// A disconnected pane waits for a single key press to reconnect, and an
    /// active IME would otherwise consume printable keys as preedit instead of
    /// delivering them as a key event.
    pub ime_disabled: bool,
}

impl Composition {
    pub fn active(&self) -> bool {
        self.anchor.is_some()
    }
    pub fn clear(&mut self) {
        self.text.clear();
        self.selected = 0..0;
        self.anchor = None;
    }
    pub fn refresh(&mut self, snapshot: &Snapshot, previous: Option<&Snapshot>, now: Instant) {
        let cursor = snapshot.cursor();
        if cursor.is_visible() {
            // The cursor can be visible but scrolled out of the viewport. It
            // must not replace the last on-screen cell a transient hide uses
            // as its fallback anchor.
            if snapshot.screen_row(cursor.point.line).is_some() {
                self.last_visible = Some(cursor.point);
            }
            self.hidden_since = None;
        } else if self.hidden_since.is_none() {
            self.hidden_since = Some(now);
        }
        let drawn = self.drawn.refresh(snapshot, previous);
        self.resting = if cursor.is_visible() {
            cursor.point
        } else {
            self.hidden_point(cursor.point, drawn, now)
        };
    }

    /// A unique painted caret is more specific than a cursor parked at the
    /// end of a redraw. Without one, preserve the transient-hide guard.
    fn hidden_point(&self, point: GridPoint, drawn: Option<GridPoint>, now: Instant) -> GridPoint {
        if let Some(point) = drawn {
            return point;
        }
        if self
            .hidden_since
            .is_none_or(|since| now.saturating_duration_since(since) < TRANSIENT_HIDE)
        {
            return self.last_visible.unwrap_or(point);
        }
        point
    }

    /// The parser may already have moved the caret since the last paint.
    /// Read it before freezing the anchor for the entire composition.
    pub fn sync_cursor(&mut self, terminal: &Terminal, frame: &Snapshot, now: Instant) {
        self.resting = match terminal.cursor_update(frame) {
            Some(CursorUpdate::Visible(point)) => point,
            Some(CursorUpdate::Hidden { point, rows }) => {
                self.hidden_point(point, self.drawn.pending(&rows, frame), now)
            }
            None => self.resting,
        };
    }

    pub fn update(&mut self, text: &str, selected: Option<Range<usize>>) {
        if text.is_empty() {
            self.clear();
            return;
        }
        if self.anchor.is_none() {
            self.anchor = Some(self.resting);
        }
        self.text = text.replace(['\r', '\n'], "");
        let length = self.text.encode_utf16().count();
        let selected = selected.unwrap_or(length..length);
        self.selected = selected.start.min(length)..selected.end.min(length);
    }
    /// The caret cell the operating system anchors the candidate window to.
    ///
    /// The row is clamped into the viewport so a candidate window always has
    /// a usable on-screen rectangle, even when the composition anchor has been
    /// scrolled away.
    pub fn candidate_bounds(
        &self,
        snapshot: &Snapshot,
        origin: Point<Pixels>,
        metrics: CellGeometry,
    ) -> Bounds<Pixels> {
        let anchor = self.anchor.unwrap_or(self.resting);
        let lines = i64::try_from(snapshot.grid().screen_lines.max(1)).unwrap_or(i64::MAX);
        let row = self.row(anchor, snapshot).clamp(0, lines - 1) as f32;
        cell_bounds(anchor, row, snapshot, origin, metrics)
    }
    /// The painted preedit rectangle, when its anchor row is on screen.
    ///
    /// Scrolling the anchor out of the viewport must not paint the preedit on
    /// top of an unrelated history row, so this returns `None` instead of
    /// falling back to a clamped row.
    pub fn paint_bounds(
        &self,
        snapshot: &Snapshot,
        origin: Point<Pixels>,
        metrics: CellGeometry,
    ) -> Option<Bounds<Pixels>> {
        let anchor = self.anchor.unwrap_or(self.resting);
        let row = self.row(anchor, snapshot);
        if row < 0 || row >= i64::try_from(snapshot.grid().screen_lines).unwrap_or(i64::MAX) {
            return None;
        }
        Some(cell_bounds(anchor, row as f32, snapshot, origin, metrics))
    }
    fn row(&self, anchor: GridPoint, snapshot: &Snapshot) -> i64 {
        let offset = i64::try_from(snapshot.display_offset()).unwrap_or(i64::MAX);
        i64::from(anchor.line).saturating_add(offset)
    }
}

fn cell_bounds(
    anchor: GridPoint,
    row: f32,
    snapshot: &Snapshot,
    origin: Point<Pixels>,
    metrics: CellGeometry,
) -> Bounds<Pixels> {
    let last_column = snapshot.grid().columns.saturating_sub(1);
    let column = anchor.column.min(last_column) as f32;
    Bounds {
        origin: point(
            origin.x + px(column * metrics.cell_width),
            origin.y + px(row * metrics.cell_height),
        ),
        size: size(px(metrics.cell_width), px(metrics.cell_height)),
    }
}

/// Converts an IME UTF-16 offset into a UTF-8 byte offset.
///
/// An offset inside a surrogate pair maps to the end of that character, and an
/// offset past the string maps to its length.
pub(super) fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= offset {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Everything [`PreeditPaint::new`] needs, kept in one value so the
/// constructor stays short.
pub(super) struct PreeditRequest<'a> {
    pub text: String,
    pub selected: Range<usize>,
    pub bounds: Bounds<Pixels>,
    pub content: Bounds<Pixels>,
    pub clip_bounds: Bounds<Pixels>,
    pub fonts: &'a FontSet,
    pub metrics: CellGeometry,
    pub palette: TerminalPalette,
}

/// One unwrapped, underlined overlay prepared before the element paints.
#[derive(Clone)]
pub(super) struct PreeditPaint {
    pub bounds: Bounds<Pixels>,
    pub line: ShapedLine,
    pub palette: TerminalPalette,
    /// The selected UTF-16 clause as a byte range inside `line`.
    pub selected_bytes: Range<usize>,
    /// The terminal content rectangle the element clips the overlay to.
    pub clip_bounds: Bounds<Pixels>,
    /// An opaque box color so a translucent theme cannot show terminal glyphs
    /// through the preedit.
    pub background: Hsla,
}

impl PreeditPaint {
    pub fn new(request: PreeditRequest<'_>, window: &Window) -> Self {
        let PreeditRequest {
            text,
            selected,
            bounds,
            content,
            clip_bounds,
            fonts,
            metrics,
            palette,
        } = request;
        let selected_bytes = selected_range(&text, &selected);
        let mut background = palette.background;
        background.a = 255;
        let runs = preedit_runs(&text, &selected_bytes, fonts, &palette, background);
        let line = window
            .text_system()
            .shape_line(text.into(), px(metrics.font_size), &runs, None);
        let paint_width = line.width().max(px(metrics.cell_width));
        // Text typed in the rightmost columns must stay readable instead of
        // running off the pane: slide the whole overlay left until it fits.
        let last_x = (content.right() - paint_width).max(content.origin.x);
        let paint_origin = point(
            bounds.origin.x.clamp(content.origin.x, last_x),
            bounds.origin.y,
        );
        let bounds = Bounds {
            origin: paint_origin,
            size: size(paint_width, px(metrics.cell_height)),
        };
        Self {
            bounds,
            line,
            palette,
            selected_bytes,
            clip_bounds,
            background: hsla(background),
        }
    }
    /// The crisp vertical bar marking the insertion point inside the preedit.
    ///
    /// It is clamped into the preedit box so a caret at the right edge stays
    /// visible instead of being clipped away.
    pub fn caret_bounds(&self) -> Bounds<Pixels> {
        let width = px(2.);
        // Keep the bar inside the part of the box the element actually paints,
        // which may give up the scrollbar gutter.
        let right = self.bounds.right().min(self.clip_bounds.right()) - width;
        let x = (self.bounds.origin.x + self.line.x_for_index(self.selected_bytes.end))
            .min(right)
            .max(self.bounds.origin.x);
        Bounds {
            origin: point(x, self.bounds.origin.y),
            size: size(width, self.bounds.size.height),
        }
    }
    pub fn paint(&self, window: &mut Window, cx: &mut App) {
        window.paint_quad(fill(self.bounds, self.background));
        let _ = self.line.paint_background(
            self.bounds.origin,
            self.bounds.size.height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        let _ = self.line.paint(
            self.bounds.origin,
            self.bounds.size.height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
        window.paint_quad(fill(self.caret_bounds(), hsla(self.palette.cursor)));
    }
}

fn selected_range(text: &str, selected: &Range<usize>) -> Range<usize> {
    let start = utf16_to_byte(text, selected.start);
    let end = utf16_to_byte(text, selected.end).max(start);
    start..end
}

/// Splits the preedit into plain, selected and plain runs.
///
/// The selected clause gets a thicker underline and a highlight box so the
/// clause the operating system is choosing between is visible without relying
/// on the platform's own candidate window.
fn preedit_runs(
    text: &str,
    selected: &Range<usize>,
    fonts: &FontSet,
    palette: &TerminalPalette,
    background: Rgba,
) -> Vec<TextRun> {
    let plain = TextRun {
        len: 0,
        font: fonts.regular().clone(),
        color: hsla(palette.foreground),
        background_color: None,
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(hsla(palette.foreground)),
            wavy: false,
        }),
        strikethrough: None,
    };
    let mut clause = plain.clone();
    clause.underline = Some(UnderlineStyle {
        thickness: px(2.),
        color: Some(hsla(palette.cursor)),
        wavy: false,
    });
    clause.background_color = Some(hsla(selection_highlight(palette, background)));
    let segments = [
        (0, selected.start, &plain),
        (selected.start, selected.end, &clause),
        (selected.end, text.len(), &plain),
    ];
    let mut runs = Vec::with_capacity(segments.len());
    for (start, end, style) in segments {
        let len = end.saturating_sub(start);
        if len == 0 {
            continue;
        }
        runs.push(TextRun {
            len,
            ..style.clone()
        });
    }
    runs
}

/// Composites the theme's selection color over the opaque preedit box.
///
/// The result is always opaque: a translucent theme must not leak the glyphs
/// underneath the preedit through the clause highlight.
fn selection_highlight(palette: &TerminalPalette, background: Rgba) -> Rgba {
    let strength = f32::from(palette.selection_background.a) / 255.0;
    if strength < 0.2 {
        background.mix(palette.foreground, 0.18).with_alpha(255)
    } else {
        background
            .mix(palette.selection_background, strength)
            .with_alpha(255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_map_to_utf8_boundaries() {
        assert_eq!(utf16_to_byte("abc", 0), 0);
        assert_eq!(utf16_to_byte("abc", 2), 2);
        assert_eq!(utf16_to_byte("abc", 3), 3);
        assert_eq!(utf16_to_byte("abc", 9), 3);
        assert_eq!(utf16_to_byte("😀a", 0), 0);
        assert_eq!(utf16_to_byte("😀a", 1), 4);
        assert_eq!(utf16_to_byte("😀a", 2), 4);
        assert_eq!(utf16_to_byte("😀a", 3), 5);
    }

    #[test]
    fn a_translucent_selection_is_composited_opaque() {
        let palette = TerminalPalette::default();
        let background = Rgba::rgb(0x10, 0x20, 0x30);
        let highlight = selection_highlight(&palette, background);
        assert_eq!(highlight.a, 255);
        assert_ne!(highlight, background);
    }

    #[test]
    fn an_invisible_selection_still_tints_the_clause() {
        let mut palette = TerminalPalette::default();
        palette.selection_background = palette.selection_background.with_alpha(0);
        let background = palette.background.with_alpha(255);
        let highlight = selection_highlight(&palette, background);
        assert_eq!(highlight.a, 255);
        assert_ne!(highlight, background);
    }
}
