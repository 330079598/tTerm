use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyElement, Background, Context, DevicePixels, Hsla, IntoElement, ParentElement, Render, Rgba,
    Styled, SvgRenderer, SvgSize, TestAppContext, Window, black, div, px, red, size, white,
};

use super::{
    TAB_GLYPH_IDS, TabIconGlyphProps, agent_logo_bytes, brand_logo_bytes, parse_hex_color,
    tab_glyph_bytes, tab_icon_glyph,
};

/// The agent logos `src/components/AgentLogo.tsx` draws.
const AGENT_IDS: &[&str] = &["claude", "codex", "opencode", "pi"];

/// The brand logos `src/components/BrandLogo.tsx` draws, in picker order.
const BRAND_IDS: &[&str] = &[
    "bash",
    "zsh",
    "nushell",
    "git",
    "github",
    "gitlab",
    "linux",
    "apple",
    "raspberry-pi",
    "docker",
    "kubernetes",
    "python",
    "nodejs",
    "go",
    "vim",
    "tmux",
    "redis",
    "postgresql",
    "mysql",
    "mongodb",
    "nginx",
    "ansible",
    "terraform",
    "google-cloud",
    "cloudflare",
];

/// Asserts that `bytes` is a self-contained UTF-8 SVG document.
fn assert_svg(id: &str, bytes: &[u8]) {
    let text = std::str::from_utf8(bytes).unwrap_or_else(|_| panic!("{id} is UTF-8"));
    assert!(
        text.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""),
        "{id} opens an SVG document"
    );
    assert!(text.trim_end().ends_with("</svg>"), "{id} closes its SVG");
    assert!(
        [
            "<path",
            "<line",
            "<circle",
            "<rect",
            "<polyline",
            "<polygon",
            "<ellipse"
        ]
        .iter()
        .any(|shape| text.contains(shape)),
        "{id} draws a shape"
    );
}

/// Asserts that the parser a window uses accepts the SVG bytes.
fn assert_parses(renderer: &SvgRenderer, id: &str, bytes: &[u8]) {
    renderer
        .parse_svg(bytes)
        .unwrap_or_else(|error| panic!("{id} parses: {error}"));
}

#[test]
fn every_tab_glyph_is_a_lucide_svg() {
    let renderer = SvgRenderer::new(Arc::new(()));
    assert_eq!(TAB_GLYPH_IDS.len(), 68, "every tab glyph is listed");
    for id in TAB_GLYPH_IDS {
        let bytes = tab_glyph_bytes(id).unwrap_or_else(|| panic!("{id} has an icon"));
        assert_svg(id, bytes);
        assert_parses(&renderer, id, bytes);
        assert!(
            bytes.starts_with(b"<!-- lucide-react "),
            "{id} is generated from lucide-react"
        );
        assert!(
            std::str::from_utf8(bytes)
                .expect("UTF-8")
                .contains("stroke=\"currentColor\""),
            "{id} is a one-color Lucide icon"
        );
    }
    assert!(tab_glyph_bytes("not-a-tab-glyph").is_none());
}

#[test]
fn every_agent_logo_is_a_self_contained_svg() {
    let renderer = SvgRenderer::new(Arc::new(()));
    assert_eq!(AGENT_IDS.len(), 4, "every agent is checked");
    for id in AGENT_IDS {
        let bytes = agent_logo_bytes(id).unwrap_or_else(|| panic!("{id} has a logo"));
        assert_svg(id, bytes);
        assert_parses(&renderer, id, bytes);
        assert!(
            std::str::from_utf8(bytes)
                .expect("UTF-8")
                .contains("<path d=\""),
            "{id} is one path"
        );
        assert!(
            std::str::from_utf8(bytes)
                .expect("UTF-8")
                .contains("fill=\"currentColor\""),
            "{id} is drawn in the tab's color"
        );
    }
    assert!(agent_logo_bytes("not-an-agent").is_none());
}

#[test]
fn antigravity_logo_is_a_self_contained_svg() {
    let renderer = SvgRenderer::new(Arc::new(()));
    let bytes = agent_logo_bytes("agy").expect("agy has a logo");
    assert_svg("agy", bytes);
    assert_parses(&renderer, "agy", bytes);
    assert!(
        std::str::from_utf8(bytes)
            .expect("UTF-8")
            .contains("fill=\"currentColor\""),
        "agy draws in the tab's color"
    );
}

#[test]
fn every_brand_logo_is_a_self_contained_svg() {
    let renderer = SvgRenderer::new(Arc::new(()));
    assert_eq!(BRAND_IDS.len(), 25, "every brand is checked");
    for id in BRAND_IDS {
        let bytes = brand_logo_bytes(id).unwrap_or_else(|| panic!("{id} has a logo"));
        assert_svg(id, bytes);
        assert_parses(&renderer, id, bytes);
        assert!(
            std::str::from_utf8(bytes)
                .expect("UTF-8")
                .contains("<path d=\""),
            "{id} is one path"
        );
        assert!(
            std::str::from_utf8(bytes)
                .expect("UTF-8")
                .contains("viewBox=\"0 0 24 24\""),
            "{id} is drawn on Simple Icons' grid"
        );
    }
    assert!(brand_logo_bytes("not-a-brand").is_none());
}

#[test]
fn parses_six_digit_hex_in_either_case() {
    assert_eq!(
        parse_hex_color("#ffffff"),
        Some(Hsla {
            h: 0.0,
            s: 0.0,
            l: 1.0,
            a: 1.0,
        })
    );
    let expected = Hsla::from(Rgba {
        r: f32::from(0x3bu8) / 255.0,
        g: f32::from(0x9au8) / 255.0,
        b: f32::from(0xe1u8) / 255.0,
        a: 1.0,
    });
    assert_eq!(parse_hex_color("#3b9ae1"), Some(expected));
    assert_eq!(
        parse_hex_color("#3B9AE1"),
        parse_hex_color("#3b9ae1"),
        "the digits are case-insensitive"
    );
}

#[test]
fn rejects_colors_that_are_not_six_hex_digits() {
    for value in [
        "", "#", "#fff", "#3b9ae11", "#3b9ae", "#gggggg", "3b9ae1", " #3b9ae1", "#3b9ae1 ",
    ] {
        assert_eq!(parse_hex_color(value), None, "{value:?} is not a color");
    }
}

/// The crate's own distro icon directory.
fn distro_directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/distro-icons")
}

#[test]
fn every_distro_logo_rasterizes_at_a_tab_icon_size() {
    let renderer = SvgRenderer::new(Arc::new(()));
    let pixels = DevicePixels(26);
    let squared = size(pixels, pixels);
    let mut checked = 0;
    for entry in std::fs::read_dir(distro_directory()).expect("the distro icon directory") {
        let path = entry.expect("a directory entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("svg") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("an icon file");
        let parsed = renderer
            .parse_svg(&bytes)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let image = renderer
            .render_parsed(&parsed, SvgSize::Size(squared))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(image.frame_count(), 1, "{} is one frame", path.display());
        assert_eq!(image.size(0), squared, "{} fills 26 pixels", path.display());
        checked += 1;
    }
    assert_eq!(checked, 35, "every distro icon is checked");
}

/// One icon with the tab's text color as the fallback.
fn glyph(icon: &str, color: &str, local_badge: bool) -> AnyElement {
    tab_icon_glyph(TabIconGlyphProps {
        icon,
        color,
        fallback_color: black(),
        size: 13.0,
        local_badge,
        badge_fg: white(),
        badge_bg: black(),
    })
}

struct Icons;

#[gpui_kit::test]
fn scaling_a_distro_logo_reuses_one_raster_at_every_animation_step(cx: &mut TestAppContext) {
    struct Pulse;
    impl Render for Pulse {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().children(
                (0..=14).map(|step| {
                    super::scaled_distro_icon("debian", 20.0, 1.0 + step as f32 / 100.0)
                }),
            )
        }
    }

    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| Pulse);
    visual.update(|window, cx| window.render_frame(cx));
    super::DISTRO_IMAGES.with(|cache| {
        assert_eq!(
            cache
                .borrow()
                .keys()
                .filter(|(slug, _)| slug == "debian")
                .count(),
            1,
        );
    });
}

impl Render for Icons {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_color(black())
            .child(glyph("terminal", "", false))
            .child(glyph("gamepad-2", "#e9853a", false))
            .child(glyph("agent:claude", "#d97757", false))
            .child(glyph("agent:not-an-agent", "", false))
            .child(glyph("logo:bash", "", false))
            .child(glyph("logo:not-a-brand", "#3b9ae1", false))
            .child(glyph("distro:ubuntu", "", false))
            .child(tab_icon_glyph(TabIconGlyphProps {
                icon: "distro:ubuntu",
                color: "",
                fallback_color: black(),
                size: 13.0,
                local_badge: true,
                badge_fg: white(),
                badge_bg: red(),
            }))
            .child(glyph("not-a-tab-glyph", "not-a-color", false))
    }
}

#[gpui_kit::test]
fn every_icon_kind_renders_in_a_window(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| Icons);
    visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            window
                .painted_quads()
                .iter()
                .any(|quad| quad.background == Background::from(red())),
            "the local badge is painted"
        );
    });
    assert!(
        super::DISTRO_IMAGES
            .with(|cache| { cache.borrow().keys().any(|(slug, _)| slug == "ubuntu") }),
        "the distribution logo is rasterized once and cached"
    );
    // The second frame reads the cached distribution raster.
    visual.update(|window, cx| window.render_frame(cx));
}
