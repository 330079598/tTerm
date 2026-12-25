//! The root layout: a fixed title bar above the content area.

use gpui_kit::{Div, Hsla, InteractiveElement, IntoElement, ParentElement, Rgba, Styled, div, px};

/// The selector of the islands content wrapper, which tests read back.
pub const ISLANDS_FRAME: &str = "workspace-islands-frame";
/// The selector of the rounded card a single islands surface paints.
pub const ISLANDS_CARD: &str = "workspace-islands-card";

/// The margin `islands.css` leaves around the workspace (`--island-margin`).
pub(crate) const ISLAND_MARGIN: f32 = 6.0;
/// The top margin, which is smaller so the panes sit close under the bar.
const ISLAND_TOP: f32 = 2.0;
/// `--island-radius`: the corner of an island card.
const ISLAND_RADIUS: f32 = 8.0;

/// How the window paints itself: its ground, its tint and its content shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameSurface {
    /// The content tint, opaque unless the window blurs behind it.
    pub background: Hsla,
    /// The ground of the islands layout: the title bar's colour.
    pub titlebar: Hsla,
    /// Whether each pane floats as a rounded card on the ground.
    pub islands: bool,
    /// Whether the content is one surface that needs its own rounded card.
    /// A tiled split workspace paints one card per pane instead.
    pub round_content: bool,
    /// Whether the window is translucent, so the tint follows the blur.
    pub blur: bool,
}

/// The opacity the content paints its theme background at over the blur.
///
/// Without the blur the window stays opaque; with it, the tint lets the
/// blur through by the saved percentage.
pub fn content_alpha(window_blur: bool, opacity_percent: u8) -> f32 {
    if window_blur {
        (f32::from(opacity_percent) / 100.0).clamp(0.0, 1.0)
    } else {
        1.0
    }
}

/// The opacity of the title bar over the blur.
///
/// The bar sits halfway between the content opacity and opaque, so its buttons
/// and tabs keep their contrast at low content opacity. This matches Tauri's
/// `--window-bar-opacity` formula in `window-blur.css`.
pub fn titlebar_alpha(window_blur: bool, opacity_percent: u8) -> f32 {
    if window_blur {
        let content = (f32::from(opacity_percent) / 100.0).clamp(0.0, 1.0);
        (content + 1.0) / 2.0
    } else {
        1.0
    }
}

/// Puts `titlebar` above `content` and paints the window background. The
/// content gets `min_h(0)` so the terminal can shrink inside the flex column.
pub fn frame(titlebar: impl IntoElement, content: impl IntoElement, background: Rgba) -> Div {
    let background = Hsla::from(background);
    styled_frame(
        titlebar,
        content,
        FrameSurface {
            background,
            titlebar: background,
            islands: false,
            round_content: false,
            blur: false,
        },
    )
}

/// Puts `titlebar` above `content` in the layout `surface` asks for.
///
/// A classic frame is one full-bleed surface. An islands frame is the ground
/// of `islands.css`: the title bar's colour runs around the content, which is
/// either a rounded card (`round_content`) or a split workspace whose panes
/// paint their own cards, so the ground shows in the gaps between them.
pub fn styled_frame(
    titlebar: impl IntoElement,
    content: impl IntoElement,
    surface: FrameSurface,
) -> Div {
    let content_area = if surface.islands {
        let mut area = div()
            .debug_selector(|| ISLANDS_FRAME.to_string())
            .flex_1()
            .min_h(px(0.0))
            .pt(px(ISLAND_TOP))
            .px(px(ISLAND_MARGIN))
            .pb(px(ISLAND_MARGIN));
        if surface.round_content {
            area = area.child(
                div()
                    .debug_selector(|| ISLANDS_CARD.to_string())
                    .size_full()
                    .rounded(px(ISLAND_RADIUS))
                    .overflow_hidden()
                    .bg(surface.background)
                    .child(content),
            );
        } else {
            area = area.child(content);
        }
        area
    } else if surface.blur {
        // Each sibling tints the blur once, so the content area carries the
        // tint only when it is the one surface; a split workspace paints one
        // tint per pane from its own connection palette.
        let area = div().flex_1().min_h(px(0.0));
        let area = if surface.round_content {
            area.bg(surface.background)
        } else {
            area
        };
        area.child(content)
    } else {
        div().flex_1().min_h(px(0.0)).child(content)
    };

    let root = div().size_full().flex().flex_col();
    let root = if surface.islands {
        // Over the blur the ground stays transparent so the system glass
        // shows through the margins and the pane gaps.
        if surface.blur {
            root
        } else {
            root.bg(surface.titlebar)
        }
    } else if surface.blur {
        root
    } else {
        root.bg(surface.background)
    };
    root.child(titlebar).child(content_area)
}

#[cfg(test)]
mod tests {
    use super::{
        FrameSurface, ISLANDS_CARD, ISLANDS_FRAME, content_alpha, styled_frame, titlebar_alpha,
    };
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        Context, Hsla, InteractiveElement, IntoElement, Render, Styled, TestAppContext,
        VisualTestContext, Window, div, px,
    };

    const BAR: f32 = 36.0;

    fn surface(islands: bool, round_content: bool) -> FrameSurface {
        blurred_surface(islands, round_content, false)
    }

    fn blurred_surface(islands: bool, round_content: bool, blur: bool) -> FrameSurface {
        FrameSurface {
            background: Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.1,
                a: if blur { 0.7 } else { 1.0 },
            },
            titlebar: Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.2,
                a: if blur { 0.85 } else { 1.0 },
            },
            islands,
            round_content,
            blur,
        }
    }

    struct FrameProbe {
        surface: FrameSurface,
    }

    impl Render for FrameProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            styled_frame(
                div().h(px(BAR)).w_full(),
                div()
                    .debug_selector(|| "frame-content".to_string())
                    .size_full(),
                self.surface,
            )
        }
    }

    fn probe(cx: &mut TestAppContext, surface: FrameSurface) -> &mut VisualTestContext {
        cx.update(gpui_kit::init);
        let (_root, visual) = cx.add_window_view(|_, _| FrameProbe { surface });
        visual.update(|window, cx| window.render_frame(cx));
        visual
    }

    #[test]
    fn the_surface_alphas_follow_the_window_blur() {
        assert_eq!(content_alpha(false, 70), 1.0);
        assert_eq!(titlebar_alpha(false, 70), 1.0);
        assert!((content_alpha(true, 70) - 0.7).abs() < 1e-6);
        assert!((titlebar_alpha(true, 70) - 0.85).abs() < 1e-6);
        assert!((titlebar_alpha(true, 40) - 0.70).abs() < 1e-6);
        assert!((titlebar_alpha(true, 95) - 0.975).abs() < 1e-6);
    }

    #[gpui_kit::test]
    fn islands_leave_the_stylesheet_margin_around_one_card(cx: &mut TestAppContext) {
        let visual = probe(cx, surface(true, true));
        let size = visual.update(|window, _| window.viewport_size());
        let area = visual
            .debug_bounds(ISLANDS_FRAME)
            .expect("the islands content wrapper is laid out");
        // The wrapper is the whole content area; its padding is what floats
        // the card inside it.
        assert!((f32::from(area.origin.x) - 0.0).abs() < 0.5);
        assert!((f32::from(area.origin.y) - BAR).abs() < 0.5);
        assert!((f32::from(area.size.width) - f32::from(size.width)).abs() < 0.5);
        assert!((f32::from(area.size.height) - (f32::from(size.height) - BAR)).abs() < 0.5);

        let card = visual
            .debug_bounds(ISLANDS_CARD)
            .expect("the single surface is a rounded card");
        assert!((f32::from(card.origin.x) - 6.0).abs() < 0.5);
        assert!((f32::from(card.origin.y) - (BAR + 2.0)).abs() < 0.5);
        assert!((f32::from(card.size.width) - (f32::from(size.width) - 12.0)).abs() < 0.5);
        assert!((f32::from(card.size.height) - (f32::from(size.height) - BAR - 8.0)).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn a_split_workspace_keeps_the_ground_and_paints_no_content_card(cx: &mut TestAppContext) {
        let visual = probe(cx, surface(true, false));
        assert!(visual.debug_bounds(ISLANDS_FRAME).is_some());
        assert!(visual.debug_bounds(ISLANDS_CARD).is_none());
        assert!(visual.debug_bounds("frame-content").is_some());
    }

    #[gpui_kit::test]
    fn a_classic_frame_is_full_bleed_and_has_no_islands(cx: &mut TestAppContext) {
        let visual = probe(cx, surface(false, true));
        assert!(visual.debug_bounds(ISLANDS_FRAME).is_none());
        assert!(visual.debug_bounds(ISLANDS_CARD).is_none());
        let content = visual
            .debug_bounds("frame-content")
            .expect("the classic content is laid out");
        assert!((f32::from(content.origin.x) - 0.0).abs() < 0.5);
        assert!((f32::from(content.origin.y) - BAR).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn islands_blur_keeps_the_same_card_geometry(cx: &mut TestAppContext) {
        let visual = probe(cx, blurred_surface(true, true, true));
        let size = visual.update(|window, _| window.viewport_size());
        let area = visual
            .debug_bounds(ISLANDS_FRAME)
            .expect("the islands wrapper stays laid out over the blur");
        assert!((f32::from(area.origin.y) - BAR).abs() < 0.5);
        assert!((f32::from(area.size.width) - f32::from(size.width)).abs() < 0.5);

        let card = visual
            .debug_bounds(ISLANDS_CARD)
            .expect("the single surface stays one rounded card");
        assert!((f32::from(card.origin.x) - 6.0).abs() < 0.5);
        assert!((f32::from(card.origin.y) - (BAR + 2.0)).abs() < 0.5);
        assert!((f32::from(card.size.width) - (f32::from(size.width) - 12.0)).abs() < 0.5);
        assert!((f32::from(card.size.height) - (f32::from(size.height) - BAR - 8.0)).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn islands_blur_split_leaves_the_panes_their_own_cards(cx: &mut TestAppContext) {
        let visual = probe(cx, blurred_surface(true, false, true));
        assert!(visual.debug_bounds(ISLANDS_FRAME).is_some());
        assert!(visual.debug_bounds(ISLANDS_CARD).is_none());
        assert!(visual.debug_bounds("frame-content").is_some());
    }

    #[gpui_kit::test]
    fn classic_blur_split_keeps_full_bleed_content(cx: &mut TestAppContext) {
        let visual = probe(cx, blurred_surface(false, false, true));
        assert!(visual.debug_bounds(ISLANDS_FRAME).is_none());
        assert!(visual.debug_bounds(ISLANDS_CARD).is_none());
        let content = visual
            .debug_bounds("frame-content")
            .expect("the split classic content is laid out");
        assert!((f32::from(content.origin.x) - 0.0).abs() < 0.5);
        assert!((f32::from(content.origin.y) - BAR).abs() < 0.5);
    }
}
