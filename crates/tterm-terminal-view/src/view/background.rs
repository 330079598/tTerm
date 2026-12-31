//! Background geometry and span composition for translucent cells.
//!
//! When the palette's background alpha is strictly between transparent and
//! opaque, the view paints every pixel inside its card itself, carrying
//! that alpha exactly once. The frame paints the padding around the grid, and
//! each row paints its default gaps plus its explicit program backgrounds.

use gpui_kit::{
    Bounds, ContentMask, Entity, Hsla, IntoElement, Pixels, Point, Styled, Window, canvas, fill,
    point, px, size,
};
use tterm_terminal::palette::Rgba;

use super::TerminalView;
use super::paint::PaintContext;
use super::row::{BackgroundSpan, RowLayout};
use super::style::hsla;

impl TerminalView {
    /// Place this invisible element inside the rounded card containing `view`.
    /// Measuring the card keeps inner edges square when a toolbar or monitor
    /// shares the card with the terminal.
    pub fn background_clip(view: Entity<Self>, radius: Pixels) -> impl IntoElement {
        canvas(
            move |bounds, _, cx| {
                let radius = radius
                    .min(bounds.size.width / 2.)
                    .min(bounds.size.height / 2.);
                view.read(cx)
                    .background_clip
                    .set(BackgroundClip { bounds, radius });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

/// GPUI clips descendants to rectangles, even when the parent has rounded corners.
#[derive(Clone, Copy, Default)]
pub(super) struct BackgroundClip {
    bounds: Bounds<Pixels>,
    radius: Pixels,
}

impl BackgroundClip {
    /// Only fills touching a corner need the card's shape. Masking the rounded
    /// card to the span keeps adjoining colors disjoint even with zero padding.
    pub(super) fn paint(self, window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
        let r = self.radius;
        if r > px(0.)
            && (bounds.top() < self.bounds.top() + r || bounds.bottom() > self.bounds.bottom() - r)
            && (bounds.left() < self.bounds.left() + r || bounds.right() > self.bounds.right() - r)
        {
            // GPUI rounds masks outwards but snaps quad edges to the nearest
            // device pixel. Keep the mask just inside those same snapped edges
            // so adjacent spans never share a pixel at fractional scales.
            let bounds = Bounds::from_corners(
                window.pixel_snap_point(bounds.origin),
                window.pixel_snap_point(bounds.bottom_right()),
            )
            .inset(px(0.25 / window.scale_factor()));
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                window.paint_quad(fill(self.bounds, color).corner_radii(r));
            });
        } else {
            window.paint_quad(fill(bounds, color));
        }
    }
}

/// Whether `background` asks the view to paint cell backgrounds at partial
/// alpha, instead of leaving the pane or window behind it to supply the color.
pub(crate) fn is_translucent(background: Rgba) -> bool {
    background.a > 0 && background.a < 255
}

/// The positive-area rectangles covering `bounds` outside `rows`.
///
/// The returned rectangles never overlap each other or `rows`, never extend
/// outside `bounds`, and always have positive width and height. Clamping the
/// intersection of `rows` with `bounds` keeps a rows rectangle that touches an
/// edge or reaches past `bounds` from producing negative sizes.
pub(crate) fn padding_bounds(bounds: Bounds<Pixels>, rows: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let left = bounds.origin.x.as_f32();
    let top = bounds.origin.y.as_f32();
    let right = left + bounds.size.width.as_f32().max(0.0);
    let bottom = top + bounds.size.height.as_f32().max(0.0);

    let rows_end_x = rows.origin.x.as_f32() + rows.size.width.as_f32().max(0.0);
    let rows_end_y = rows.origin.y.as_f32() + rows.size.height.as_f32().max(0.0);
    let rows_left = rows.origin.x.as_f32().clamp(left, right);
    let rows_top = rows.origin.y.as_f32().clamp(top, bottom);
    let rows_right = rows_end_x.clamp(left, right);
    let rows_bottom = rows_end_y.clamp(top, bottom);

    let candidates = [
        (left, top, right - left, rows_top - top),
        (left, rows_bottom, right - left, bottom - rows_bottom),
        (left, rows_top, rows_left - left, rows_bottom - rows_top),
        (
            rows_right,
            rows_top,
            right - rows_right,
            rows_bottom - rows_top,
        ),
    ];
    candidates
        .into_iter()
        .filter(|(_, _, width, height)| *width > 0.0 && *height > 0.0)
        .map(|(x, y, width, height)| Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        })
        .collect()
}

/// Emits the background rectangles a row needs for `palette_background`.
///
/// An opaque or fully transparent palette keeps the program's own spans
/// untouched. A translucent palette fills the gaps between them with the
/// palette background and gives every span its exact alpha, so each pixel is
/// painted once with that alpha and no layer stacks on another.
pub(crate) fn for_each_row_background(
    width: usize,
    backgrounds: &[BackgroundSpan],
    palette_background: Rgba,
    mut emit: impl FnMut(BackgroundSpan),
) {
    if !is_translucent(palette_background) {
        for span in backgrounds {
            emit(*span);
        }
        return;
    }
    let alpha = palette_background.a;
    let default_color = palette_background.with_alpha(alpha);
    let mut cursor = 0usize;
    for span in backgrounds {
        let start = span.start.max(cursor).min(width);
        let end = span.start.saturating_add(span.len).min(width);
        if start >= end {
            continue;
        }
        if start > cursor {
            emit(BackgroundSpan {
                start: cursor,
                len: start - cursor,
                color: default_color,
            });
        }
        emit(BackgroundSpan {
            start,
            len: end - start,
            color: span.color.with_alpha(alpha),
        });
        cursor = end;
    }
    if cursor < width {
        emit(BackgroundSpan {
            start: cursor,
            len: width - cursor,
            color: default_color,
        });
    }
}

impl PaintContext<'_> {
    /// Paints one row's program backgrounds and any translucent default gaps.
    pub(super) fn paint_row_backgrounds(&mut self, origin: Point<Pixels>, row: &RowLayout) {
        let cell_width = self.metrics.cell_width;
        let cell_height = self.metrics.cell_height;
        for_each_row_background(
            row.width,
            &row.backgrounds,
            self.palette.background,
            |span| {
                if span.len == 0 {
                    return;
                }
                self.background_clip.paint(
                    self.window,
                    Bounds {
                        origin: point(origin.x + px(span.start as f32 * cell_width), origin.y),
                        size: size(px(span.len as f32 * cell_width), px(cell_height)),
                    },
                    hsla(span.color),
                );
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(
        width: usize,
        backgrounds: &[BackgroundSpan],
        palette_background: Rgba,
    ) -> Vec<BackgroundSpan> {
        let mut output = Vec::new();
        for_each_row_background(width, backgrounds, palette_background, |span| {
            output.push(span);
        });
        output
    }

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(width), px(height)),
        }
    }

    fn area(bounds: Bounds<Pixels>) -> f32 {
        bounds.size.width.as_f32() * bounds.size.height.as_f32()
    }

    fn assert_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) {
        assert!(inner.origin.x >= outer.origin.x);
        assert!(inner.origin.y >= outer.origin.y);
        assert!(inner.size.width > px(0.0));
        assert!(inner.size.height > px(0.0));
        assert!(inner.right() <= outer.right());
        assert!(inner.bottom() <= outer.bottom());
    }

    fn overlaps(a: Bounds<Pixels>, b: Bounds<Pixels>) -> bool {
        a.size.width.as_f32() > 0.0
            && a.size.height.as_f32() > 0.0
            && b.size.width.as_f32() > 0.0
            && b.size.height.as_f32() > 0.0
            && a.origin.x.as_f32() < b.right().as_f32()
            && b.origin.x.as_f32() < a.right().as_f32()
            && a.origin.y.as_f32() < b.bottom().as_f32()
            && b.origin.y.as_f32() < a.bottom().as_f32()
    }

    #[test]
    fn padding_splits_an_interior_rows_rectangle_without_overlap() {
        let outer = bounds(10.0, 20.0, 100.0, 80.0);
        let rows = bounds(15.0, 25.0, 70.0, 50.0);
        let pieces = padding_bounds(outer, rows);
        assert_eq!(pieces.len(), 4);
        for (index, piece) in pieces.iter().enumerate() {
            assert_inside(*piece, outer);
            assert!(!overlaps(*piece, rows));
            for other in &pieces[index + 1..] {
                assert!(!overlaps(*piece, *other));
            }
        }
        let total: f32 = pieces.iter().map(|piece| area(*piece)).sum();
        assert_eq!(total + area(rows), area(outer));
    }

    #[test]
    fn padding_never_produces_negative_sizes() {
        let outer = bounds(0.0, 0.0, 100.0, 60.0);
        for rows in [
            bounds(0.0, 0.0, 100.0, 60.0),
            bounds(0.0, 0.0, 100.0, 20.0),
            bounds(-40.0, -10.0, 200.0, 100.0),
            bounds(120.0, 70.0, 30.0, 30.0),
            bounds(20.0, 10.0, 0.0, 0.0),
        ] {
            let pieces = padding_bounds(outer, rows);
            for piece in &pieces {
                assert_inside(*piece, outer);
                assert!(!overlaps(*piece, rows));
            }
            let total: f32 = pieces.iter().map(|piece| area(*piece)).sum();
            let clipped = overlaps(bounds(0.0, 0.0, 100.0, 60.0), rows);
            if !clipped {
                assert_eq!(total, area(outer));
            }
        }
    }

    #[test]
    fn translucent_mode_treats_opaque_and_zero_alpha_as_unchanged() {
        for alpha in [0u8, 255] {
            let background = Rgba::new(0x1b, 0x1d, 0x23, alpha);
            let explicit = [BackgroundSpan {
                start: 2,
                len: 3,
                color: Rgba::new(0x10, 0x20, 0x30, 255),
            }];
            assert_eq!(spans(8, &explicit, background), explicit);
            assert!(spans(8, &[], background).is_empty());
            assert!(!is_translucent(background));
        }
    }

    #[test]
    fn a_blank_row_paints_one_full_width_default_span() {
        let background = Rgba::new(0x1b, 0x1d, 0x23, 180);
        assert!(is_translucent(background));
        let output = spans(12, &[], background);
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].start, 0);
        assert_eq!(output[0].len, 12);
        assert_eq!(output[0].color, background);
        assert_eq!(output[0].color.a, 180);
    }

    #[test]
    fn a_fully_explicit_row_has_no_default_gaps() {
        let background = Rgba::new(0x1b, 0x1d, 0x23, 180);
        let explicit = [
            BackgroundSpan {
                start: 0,
                len: 5,
                color: Rgba::new(0x2a, 0x2d, 0x35, 255),
            },
            BackgroundSpan {
                start: 5,
                len: 7,
                color: Rgba::new(0x33, 0x66, 0x99, 255),
            },
        ];
        let output = spans(12, &explicit, background);
        assert_eq!(output.len(), 2);
        assert_eq!((output[0].start, output[0].len), (0, 5));
        assert_eq!(output[0].color, Rgba::new(0x2a, 0x2d, 0x35, 180));
        assert_eq!((output[1].start, output[1].len), (5, 7));
        assert_eq!(output[1].color, Rgba::new(0x33, 0x66, 0x99, 180));
        for span in &output {
            assert_eq!(span.color.a, 180);
        }
    }

    #[test]
    fn a_mixed_row_fills_the_gaps_around_explicit_spans() {
        let background = Rgba::new(0x1b, 0x1d, 0x23, 180);
        let explicit = [BackgroundSpan {
            start: 4,
            len: 5,
            color: Rgba::new(0x33, 0x66, 0x99, 255),
        }];
        let output = spans(15, &explicit, background);
        assert_eq!(output.len(), 3);
        assert_eq!((output[0].start, output[0].len), (0, 4));
        assert_eq!((output[1].start, output[1].len), (4, 5));
        assert_eq!((output[2].start, output[2].len), (9, 6));
        assert_eq!(output[0].color, background);
        assert_eq!(output[1].color, Rgba::new(0x33, 0x66, 0x99, 180));
        assert_eq!(output[2].color, background);
        let mut cursor = 0usize;
        for span in &output {
            assert_eq!(span.start, cursor);
            assert_eq!(span.color.a, 180);
            cursor += span.len;
        }
        assert_eq!(cursor, 15);
    }
}
