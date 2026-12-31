//! The icons a tab can show, matching `src/components/TabIcon.tsx`.
//!
//! A tab icon is one of four things: a Lucide glyph, an AI agent's logo, a
//! shell's or tool's logo, or a distribution's logo. The first three are
//! one-color marks, so GPUI's SVG element can draw them as an alpha mask in
//! the tab's color. A distribution logo carries its own colors, so
//! [`distro_icon`] rasterizes it and paints the image instead.
//!
//! `tterm-core` owns the ids and what a tab resolves to; this crate owns the
//! bytes, so the toolkit keeps no dependency on the model crate.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::{
    AnyElement, App, Bounds, Corners, DevicePixels, Hsla, IntoElement, ParentElement, Pixels,
    RenderImage, Rgba, SharedString, Size, Styled, SvgSize, TransformationMatrix, Window, canvas,
    div, px, svg,
};

use crate::components::distro_icons::distro_icon_bytes;
use crate::components::icons::CHEVRON_RIGHT;

/// The glyph shown for an id this module does not know.
const FALLBACK_GLYPH: &str = "terminal";

/// Wraps one Simple Icons path in the self-contained SVG the logo tables embed.
///
/// The path data is copied from the React client, so the mark is drawn on the
/// same 24 by 24 grid in both clients and embeds no font or external asset.
macro_rules! simple_icon {
    ($path:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="currentColor"><path d=""#,
            $path,
            r#""/></svg>"#
        )
        .as_bytes()
    };
}

/// The Lucide glyphs a tab icon can name, in picker order.
///
/// This list mirrors `tterm_core::workspace::tab_icons::TAB_ICON_IDS`, which decides
/// what a tab may choose; the test below keeps this table and those files in
/// step.
macro_rules! tab_glyphs {
    ($($id:literal),* $(,)?) => {
        /// The SVG bytes of a Lucide tab glyph, or `None` for another id.
        pub fn tab_glyph_bytes(id: &str) -> Option<&'static [u8]> {
            match id {
                $($id => Some(include_bytes!(concat!(
                    "../../assets/icons/",
                    $id,
                    ".svg"
                ))),)*
                _ => None,
            }
        }

        /// Every id [`tab_glyph_bytes`] answers for.
        #[cfg(test)]
        const TAB_GLYPH_IDS: &[&str] = &[$($id),*];
    };
}

tab_glyphs! {
    "terminal",
    "square-terminal",
    "square-chevron-right",
    "chevron-right",
    "code",
    "braces",
    "brackets",
    "hash",
    "binary",
    "file-code",
    "bot",
    "sparkles",
    "git-branch",
    "git-merge",
    "git-commit-horizontal",
    "package",
    "layers",
    "puzzle",
    "wrench",
    "hammer",
    "server",
    "database",
    "cloud",
    "container",
    "box",
    "cpu",
    "hard-drive",
    "network",
    "globe",
    "wifi",
    "monitor",
    "laptop",
    "usb",
    "zap",
    "flame",
    "rocket",
    "bug",
    "shield",
    "lock",
    "key",
    "star",
    "heart",
    "flag",
    "bookmark",
    "bell",
    "eye",
    "target",
    "crown",
    "gem",
    "anchor",
    "compass",
    "fish",
    "leaf",
    "tree-pine",
    "sun",
    "moon",
    "snowflake",
    "coffee",
    "cat",
    "dog",
    "bird",
    "rabbit",
    "turtle",
    "ghost",
    "skull",
    "gamepad-2",
    "music",
    "palette",
}

mod agent_logos;
mod brand_logos;

#[cfg(test)]
mod tests;

/// An AI agent's logo bytes, or `None` for an agent without one.
pub fn agent_logo_bytes(id: &str) -> Option<&'static [u8]> {
    agent_logos::LOGOS
        .iter()
        .find_map(|(agent, bytes)| (*agent == id).then_some(*bytes))
}

/// A shell's or tool's logo bytes, or `None` for an id without one.
pub fn brand_logo_bytes(id: &str) -> Option<&'static [u8]> {
    brand_logos::LOGOS
        .iter()
        .find_map(|(brand, bytes)| (*brand == id).then_some(*bytes))
}

thread_local! {
    /// Rasterized distribution logos by slug and physical pixel size, so a
    /// repaint reuses the image instead of parsing the SVG again.
    static DISTRO_IMAGES: RefCell<HashMap<(SharedString, i32), Arc<RenderImage>>> =
        RefCell::new(HashMap::new());
}

/// A distribution's logo in its own colors, drawn `size` points square.
///
/// GPUI's SVG element renders an SVG as an alpha mask in the text color, which
/// would flatten a multi-color distribution logo. The bytes are therefore
/// rasterized at the window's scale factor and painted as an image. If
/// rasterization fails, the same SVG is painted as a monochrome mask in the
/// inherited text color instead of showing nothing.
pub fn distro_icon(slug: &str, size: f32) -> AnyElement {
    scaled_distro_icon(slug, size, 1.0)
}

/// Scales a logo about its center at paint time. All animation frames share
/// the same layout size and cached raster at the window's display scale.
pub fn scaled_distro_icon(slug: &str, size: f32, scale: f32) -> AnyElement {
    let slug = SharedString::from(slug);
    canvas(
        move |bounds, window, cx| {
            let physical = (f32::from(bounds.size.width) * window.scale_factor()).round();
            rasterized_distro(&slug, physical.max(1.0) as i32, cx).ok_or(slug)
        },
        move |bounds, image, window, cx| {
            let bounds = bounds.dilate(bounds.size.width * ((scale - 1.0) * 0.5));
            match image {
                Ok(image) => {
                    let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
                }
                Err(slug) => paint_monochrome_fallback(&slug, bounds, window, cx),
            }
        },
    )
    .size(px(size))
    .into_any_element()
}

/// The cached raster for `slug` at `pixels` square, rendering it on a miss.
fn rasterized_distro(slug: &SharedString, pixels: i32, cx: &App) -> Option<Arc<RenderImage>> {
    let key = (slug.clone(), pixels);
    if let Some(image) = DISTRO_IMAGES.with(|cache| cache.borrow().get(&key).cloned()) {
        return Some(image);
    }
    let renderer = cx.svg_renderer();
    let parsed = renderer.parse_svg(distro_icon_bytes(slug)).ok()?;
    let squared = Size {
        width: DevicePixels(pixels),
        height: DevicePixels(pixels),
    };
    let image = renderer
        .render_parsed(&parsed, SvgSize::Size(squared))
        .ok()?;
    DISTRO_IMAGES.with(|cache| cache.borrow_mut().insert(key, image.clone()));
    Some(image)
}

/// Paints a distribution logo as an alpha mask, for when the raster failed.
///
/// This is the code path `gpui_kit::svg()` takes, used directly because the
/// canvas has already been laid out and cannot give way to another element.
/// The sprite atlas keys SVG masks by path, so each slug needs its own path to
/// keep two logos from sharing one mask.
fn paint_monochrome_fallback(slug: &str, bounds: Bounds<Pixels>, window: &mut Window, cx: &App) {
    let color = window.text_style().color;
    let path = SharedString::from(format!("distro-icon:{slug}"));
    let data = distro_icon_bytes(slug);
    let _ = window.paint_svg(
        bounds,
        path,
        Some(data),
        TransformationMatrix::unit(),
        color,
        cx,
    );
}

/// Parses an `#rrggbb` color in either case into an opaque color.
pub fn parse_hex_color(hex: &str) -> Option<Hsla> {
    let bytes = hex.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return None;
    }
    let mut channels = [0u8; 3];
    for (index, channel) in channels.iter_mut().enumerate() {
        let high = hex_digit(bytes[1 + index * 2])?;
        let low = hex_digit(bytes[2 + index * 2])?;
        *channel = (high << 4) | low;
    }
    Some(Hsla::from(Rgba {
        r: f32::from(channels[0]) / 255.0,
        g: f32::from(channels[1]) / 255.0,
        b: f32::from(channels[2]) / 255.0,
        a: 1.0,
    }))
}

/// The value of one hexadecimal digit.
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// A tab icon and the colors around it, from the React `TabIconGlyph`.
pub struct TabIconGlyphProps<'a> {
    /// The icon id: a glyph id, or `agent:`, `logo:` or `distro:` and one.
    pub icon: &'a str,
    /// The chosen `#rrggbb` color, or an empty string for `fallback_color`.
    pub color: &'a str,
    /// The tab's text color, which an empty `color` falls back to.
    pub fallback_color: Hsla,
    /// The icon's edge length in points.
    pub size: f32,
    /// Whether a distribution logo carries the local-shell badge.
    pub local_badge: bool,
    /// The badge's foreground, the chevron's color.
    pub badge_fg: Hsla,
    /// The badge's background.
    pub badge_bg: Hsla,
}

/// The icon in front of a tab's title, or its title-less fallback glyph.
pub fn tab_icon_glyph(props: TabIconGlyphProps<'_>) -> AnyElement {
    let tint = parse_hex_color(props.color).unwrap_or(props.fallback_color);
    if let Some(agent) = props.icon.strip_prefix("agent:") {
        return logo_icon(agent_logo_bytes(agent), tint, props.size);
    }
    if let Some(brand) = props.icon.strip_prefix("logo:") {
        return logo_icon(brand_logo_bytes(brand), tint, props.size);
    }
    if let Some(slug) = props.icon.strip_prefix("distro:") {
        let logo = distro_icon(slug, props.size);
        return if props.local_badge {
            badged_icon(logo, props.size, props.badge_fg, props.badge_bg)
        } else {
            logo
        };
    }
    glyph_icon(props.icon, tint, props.size)
}

/// A monochrome logo, or the fallback glyph when the id is unknown.
fn logo_icon(bytes: Option<&'static [u8]>, tint: Hsla, size: f32) -> AnyElement {
    match bytes {
        Some(bytes) => icon_svg(bytes, tint, size),
        None => glyph_icon(FALLBACK_GLYPH, tint, size),
    }
}

/// A Lucide glyph in `tint`, or the fallback glyph when the id is unknown.
fn glyph_icon(id: &str, tint: Hsla, size: f32) -> AnyElement {
    let bytes = tab_glyph_bytes(id)
        .or_else(|| tab_glyph_bytes(FALLBACK_GLYPH))
        .unwrap_or_default();
    icon_svg(bytes, tint, size)
}

/// The SVG element every one-color mark uses.
fn icon_svg(bytes: &'static [u8], tint: Hsla, size: f32) -> AnyElement {
    svg()
        .data(bytes)
        .size(px(size))
        .text_color(tint)
        .into_any_element()
}

/// A distribution logo with the local-shell badge in its bottom-right corner.
///
/// The badge is a square rather than a dot because the attention marks beside
/// a tab are dots, and it sits just outside the logo as the React version does.
fn badged_icon(logo: AnyElement, size: f32, badge_fg: Hsla, badge_bg: Hsla) -> AnyElement {
    div()
        .relative()
        .flex()
        .flex_none()
        .size(px(size))
        .child(logo)
        .child(
            div()
                .absolute()
                .right(px(-3.0))
                .bottom(px(-2.0))
                .flex()
                .items_center()
                .justify_center()
                .size(px(8.0))
                .rounded(px(2.0))
                .bg(badge_bg)
                .text_color(badge_fg)
                .child(svg().data(CHEVRON_RIGHT).size(px(7.0)).text_color(badge_fg)),
        )
        .into_any_element()
}
