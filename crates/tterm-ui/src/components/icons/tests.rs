use std::sync::Arc;

use gpui_kit::{DevicePixels, SvgRenderer, SvgSize, size};

use super::DRAWINGS;

#[test]
fn toolbar_glyphs_render_at_standard_and_double_density() {
    let renderer = SvgRenderer::new(Arc::new(()));
    for &data in DRAWINGS {
        let svg = renderer.parse_svg(data).unwrap();
        for side in [DevicePixels(16), DevicePixels(32)] {
            let image = renderer
                .render_parsed(&svg, SvgSize::Size(size(side, side)))
                .unwrap();
            let pixels = image.as_bytes(0).unwrap().as_chunks::<4>().0;
            assert!(pixels.iter().any(|pixel| pixel[3] != 0));
        }
    }
}
