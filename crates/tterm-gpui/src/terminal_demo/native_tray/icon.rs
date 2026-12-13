//! The tray artwork: the application icon, and the red dot that marks unseen
//! notifications in its top right corner.
//!
//! Linux never installs a tray icon (`present` there is a no-op), so none of
//! this artwork is compiled for that target.

/// The red the attention dot is painted with.
#[cfg(not(target_os = "linux"))]
const DOT_RGB: [u8; 3] = [0xE8, 0x11, 0x23];

/// The application icon, embedded so a moved install directory cannot leave
/// the tray icon without art.
#[cfg(not(target_os = "linux"))]
const ICON_PNG: &[u8] = include_bytes!("../../../../../src-tauri/icons/32x32.png");

/// Decodes the embedded icon into the RGBA form tray-icon accepts.
#[cfg(not(target_os = "linux"))]
pub(super) fn icon(attention: bool) -> Result<tray_icon::Icon, String> {
    let image = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png)
        .map_err(|error| format!("Failed to decode the tray icon: {error}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let rgba = if attention {
        dotted_rgba(image.as_raw(), width, height)
    } else {
        image.into_raw()
    };
    tray_icon::Icon::from_rgba(rgba, width, height)
        .map_err(|error| format!("Failed to build the tray icon: {error}"))
}

/// The icon with a red dot in its top right corner. A clear ring cuts the dot
/// out of the icon so it stands apart on any tray background.
#[cfg(not(target_os = "linux"))]
pub(super) fn dotted_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut pixels = rgba.to_vec();
    if width == 0 || height == 0 {
        return pixels;
    }
    let size = width.min(height) as f32;
    let radius = size * 0.15;
    let ring = (size * 0.05).max(1.0);
    let (center_x, center_y) = (width as f32 - radius - ring, radius + ring);
    for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (index % width as usize) as f32 + 0.5;
        let y = (index / width as usize) as f32 + 0.5;
        let distance = (x - center_x).hypot(y - center_y);
        // How much of the pixel the dot, and the dot with its ring, cover.
        let dot = (radius + 0.5 - distance).clamp(0.0, 1.0);
        let cut = (radius + ring + 0.5 - distance).clamp(0.0, 1.0);
        let kept = f32::from(pixel[3]) / 255.0 * (1.0 - cut) * (1.0 - dot);
        let alpha = dot + kept;
        if alpha <= 0.0 {
            pixel.fill(0);
            continue;
        }
        for (channel, dot_channel) in pixel.iter_mut().zip(DOT_RGB) {
            let color = f32::from(dot_channel) * dot + f32::from(*channel) * kept;
            *channel = (color / alpha).round() as u8;
        }
        pixel[3] = (alpha * 255.0).round() as u8;
    }
    pixels
}
