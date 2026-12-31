//! The tray artwork: the logo crab with no tile behind it, drawn at the tray's
//! pixel size from the frame the animation is on, and the red dot that marks
//! unseen notifications in its top right corner.
//!
//! macOS shows the artwork as a template image, which the menu bar tints to
//! suit itself, light or dark; the dot then takes the crab's tint instead of
//! red. Windows shows it as it is, so it gets the crab that stands out on the
//! taskbar's colour mode, read again whenever the icon is redrawn. A Linux
//! panel's colour cannot be read at all, and GNOME's stays dark even in light
//! mode, so there the crab is white with a dark outline, which shows on both.

use tterm_ui::components::logo_crab::LogoCrabStill;

use super::raster::{self, Ink};

/// The red the attention dot is painted with.
const DOT_RGB: [u8; 3] = [0xE8, 0x11, 0x23];

/// The logo's ink.
#[cfg(not(target_os = "macos"))]
const LOGO_INK: [u8; 3] = [0x17, 0x18, 0x1c];

/// The artwork's size in pixels and its pixels per point. The menu bar
/// template is drawn for Retina screens, 36 px for an 18 pt tall icon, and
/// wide enough for the crab at that height. Windows and Linux ignore the
/// scale and take the square icon their trays scale down from.
#[cfg(target_os = "macos")]
pub(super) const SIZE: (u32, u32, f64) = (54, 36, 2.0);
// Supersample the unoutlined Windows crab so the narrow stalks and claws
// retain solid interiors before the shell scales the icon down.
#[cfg(windows)]
pub(super) const SIZE: (u32, u32, f64) = (64, 64, 1.0);
#[cfg(target_os = "linux")]
pub(super) const SIZE: (u32, u32, f64) = (32, 32, 1.0);

/// How the crab is coloured. The menu bar only reads a template's alpha, so
/// black is as good as any.
#[cfg(target_os = "macos")]
pub(super) fn ink() -> Ink {
    Ink {
        fill: [0, 0, 0],
        outline: None,
    }
}

/// How the crab is coloured: in the colour that contrasts with the taskbar's
/// current colour mode.
#[cfg(windows)]
pub(super) fn ink() -> Ink {
    let fill = if tterm_platform::native::taskbar::uses_light_theme() {
        LOGO_INK
    } else {
        [0xff; 3]
    };
    Ink {
        fill,
        outline: None,
    }
}

/// How the crab is coloured: white, outlined in the logo's ink.
#[cfg(target_os = "linux")]
pub(super) fn ink() -> Ink {
    Ink {
        fill: [0xff; 3],
        outline: Some(LOGO_INK),
    }
}

/// The RGBA pixels of `still`, with the attention dot when `attention`.
pub(super) fn rgba(still: &LogoCrabStill, attention: bool) -> Result<Vec<u8>, String> {
    let (width, height, _) = SIZE;
    let pixels = raster::rasterize(still, width, height, ink())?;
    Ok(if attention {
        dotted_rgba(&pixels, width, height)
    } else {
        pixels
    })
}

/// `still` as the icon tray-icon accepts.
pub(super) fn icon(still: &LogoCrabStill, attention: bool) -> Result<tray_icon::Icon, String> {
    let (width, height, scale) = SIZE;
    tray_icon::Icon::from_rgba_with_scale(rgba(still, attention)?, width, height, scale)
        .map_err(|error| format!("Failed to build the tray icon: {error}"))
}

/// The icon with a red dot in its top right corner. A clear ring cuts the dot
/// out of the icon so it stands apart on any tray background.
pub(super) fn dotted_rgba(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut pixels = rgba.to_vec();
    if width == 0 || height == 0 {
        return pixels;
    }
    let size = width.min(height) as f32;
    // Keep the Windows dot just under three pixels across at 16 px so the
    // raised claw and right eye remain visible during a wave.
    let (radius, ring) = if cfg!(windows) {
        (size * 0.09, size * 0.03)
    } else {
        (size * 0.15, size * 0.05)
    };
    let ring = ring.max(1.0);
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
