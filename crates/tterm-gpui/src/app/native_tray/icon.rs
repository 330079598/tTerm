//! The tray artwork: the logo's crab with no tile behind it, and the red dot
//! that marks unseen notifications in its top right corner.
//!
//! macOS shows the artwork as a template image, which the menu bar tints to
//! suit itself, light or dark; the dot then takes the crab's tint instead of
//! red. Windows shows it as it is, so it gets the crab that stands out on the
//! taskbar's colour mode, read again whenever the icon is redrawn.
//!
//! Linux never installs a tray icon (`present` there is a no-op), so none of
//! this artwork is compiled for that target.

/// The red the attention dot is painted with.
#[cfg(not(target_os = "linux"))]
const DOT_RGB: [u8; 3] = [0xE8, 0x11, 0x23];

/// The template for the menu bar, embedded, as every artwork here is, so a
/// moved install directory cannot leave the tray icon without art.
#[cfg(target_os = "macos")]
const MENU_BAR_PNG: &[u8] = include_bytes!("../../../resources/icons/tray-macos.png");

/// The dark crab, for a light taskbar.
#[cfg(windows)]
const LIGHT_TASKBAR_PNG: &[u8] = include_bytes!("../../../resources/icons/tray-windows-light.png");

/// The white crab, for a dark taskbar.
#[cfg(windows)]
const DARK_TASKBAR_PNG: &[u8] = include_bytes!("../../../resources/icons/tray-windows-dark.png");

/// The artwork's pixels per point. The menu bar template is drawn for Retina
/// screens, 36 px for an 18 pt tall icon; Windows ignores the scale.
#[cfg(target_os = "macos")]
const SCALE: f64 = 2.0;
#[cfg(windows)]
const SCALE: f64 = 1.0;

/// The encoded artwork the tray shows now.
#[cfg(target_os = "macos")]
pub(super) fn artwork() -> &'static [u8] {
    MENU_BAR_PNG
}

/// The encoded artwork the tray shows now: the crab that contrasts with the
/// taskbar's current colour mode.
#[cfg(windows)]
pub(super) fn artwork() -> &'static [u8] {
    if tterm_platform::native::taskbar::uses_light_theme() {
        LIGHT_TASKBAR_PNG
    } else {
        DARK_TASKBAR_PNG
    }
}

/// Decodes the current artwork into the RGBA form tray-icon accepts.
#[cfg(not(target_os = "linux"))]
pub(super) fn icon(attention: bool) -> Result<tray_icon::Icon, String> {
    let image = image::load_from_memory_with_format(artwork(), image::ImageFormat::Png)
        .map_err(|error| format!("Failed to decode the tray icon: {error}"))?
        .into_rgba8();
    let (width, height) = image.dimensions();
    let rgba = if attention {
        dotted_rgba(image.as_raw(), width, height)
    } else {
        image.into_raw()
    };
    tray_icon::Icon::from_rgba_with_scale(rgba, width, height, SCALE)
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
