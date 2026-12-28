//! Turns one frame of the logo crab into tray pixels.
//!
//! A tray icon is a bitmap the application hands over, so every frame of the
//! animation is filled on the CPU at the icon's own pixel size rather than
//! drawn by GPUI.

use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use tterm_ui::components::logo_crab::{LOGO_CRAB_RATIO, LogoCrabStill};

/// The clear margin, in pixels, kept around the crab for its antialiased edge.
const MARGIN: f32 = 1.0;

/// How wide the outline is, in pixels, on each side of an edge.
const OUTLINE: f32 = 1.0;

/// How the crab is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Ink {
    /// The crab's own colour.
    pub(super) fill: [u8; 3],
    /// A colour drawn around every edge, outside and inside the holes, so the
    /// crab stands out on a background of any colour.
    pub(super) outline: Option<[u8; 3]>,
}

/// `still` drawn in `ink`, as large as a `width` × `height` bitmap allows and
/// centred in it, as straight (not premultiplied) RGBA rows.
pub(super) fn rasterize(
    still: &LogoCrabStill,
    width: u32,
    height: u32,
    ink: Ink,
) -> Result<Vec<u8>, String> {
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| format!("A {width}×{height} tray icon has no pixels to draw in"))?;
    let margin = MARGIN + if ink.outline.is_some() { OUTLINE } else { 0.0 };
    let (width, height) = (width as f32, height as f32);
    let scale = ((width - 2.0 * margin) / LOGO_CRAB_RATIO).min(height - 2.0 * margin);
    let transform = Transform::from_row(
        scale,
        0.0,
        0.0,
        scale,
        (width - LOGO_CRAB_RATIO * scale) / 2.0,
        (height - scale) / 2.0,
    );
    let paths: Vec<Path> = still.parts.iter().filter_map(|part| path(part)).collect();
    // Every outline goes down before any fill, so where two parts overlap,
    // such as an arm entering the body, no outline is drawn across the join.
    if let Some(outline) = ink.outline {
        let stroke = Stroke {
            width: 2.0 * OUTLINE / scale,
            ..Stroke::default()
        };
        let paint = paint(outline);
        for path in &paths {
            pixmap.stroke_path(path, &paint, &stroke, transform, None);
        }
    }
    let paint = paint(ink.fill);
    for path in &paths {
        pixmap.fill_path(path, &paint, FillRule::EvenOdd, transform, None);
    }
    Ok(pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect())
}

/// One part's contours as a single path, or `None` when they collapse to
/// nothing.
fn path(part: &[Vec<[f32; 2]>]) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for contour in part {
        if let Some(([x, y], rest)) = contour.split_first() {
            builder.move_to(*x, *y);
            for [x, y] in rest {
                builder.line_to(*x, *y);
            }
            builder.close();
        }
    }
    builder.finish()
}

fn paint(color: [u8; 3]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], u8::MAX);
    paint.anti_alias = true;
    paint
}
