//! The root layout: a fixed title bar above the content area.

use gpui_kit::{Div, Hsla, InteractiveElement, IntoElement, ParentElement, Rgba, Styled, div, px};

use super::island_cutout::{self, CardOpacity, IslandHoles};

/// The selector of the islands content wrapper, which tests read back.
pub const ISLANDS_FRAME: &str = "workspace-islands-frame";
/// The selector of the rounded card a single islands surface paints.
pub const ISLANDS_CARD: &str = "workspace-islands-card";
/// The selector of the vector cutout ground painted around the cards.
pub const ISLANDS_CUTOUT: &str = "workspace-islands-cutout";

/// The default margin `islands.css` leaves around the workspace
/// (`--island-margin`).
pub(crate) const ISLAND_MARGIN: f32 = 6.0;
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
    /// The saved gap around and between floating panes, in pixels.
    pub island_gap: f32,
}

/// The top margin of an islands frame: a third of the gap, at least 1px.
pub(crate) fn island_top_margin(gap: f32) -> f32 {
    if gap <= 0.0 {
        0.0
    } else {
        (gap / 3.0).clamp(1.0, gap)
    }
}

/// The corner radius of an islands card; a zero gap leaves square corners.
pub(crate) fn island_corner_radius(gap: f32) -> f32 {
    if gap <= 0.0 { 0.0 } else { ISLAND_RADIUS }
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

/// The alpha of a settings card over the window blur.
///
/// The card stays translucent so the blur shows through, while the scale keeps
/// its contrast between the faint and opaque ends of the opacity slider.
pub fn settings_card_alpha(window_blur: bool, opacity_percent: u8) -> f32 {
    if window_blur {
        (content_alpha(true, opacity_percent) * 0.55).clamp(0.18, 0.58)
    } else {
        1.0
    }
}

/// The alpha a terminal view paints its background with over the blur.
///
/// Without the blur the view stays opaque. With the blur and the cell
/// background switch off, the frame paints the tint and the view clears its
/// background. With both on, the view paints its own background at the saved
/// opacity so the frame adds no second layer.
pub fn cell_background_alpha(
    window_blur: bool,
    window_blur_cells: bool,
    opacity_percent: u8,
) -> u8 {
    if !window_blur {
        255
    } else if !window_blur_cells {
        0
    } else {
        ((content_alpha(true, opacity_percent) * 255.0).round() as u8).clamp(1, 254)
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
            island_gap: ISLAND_MARGIN,
        },
    )
}

/// Paints the islands ground around the recorded cards, cutting them out.
fn cutout_ground(color: Hsla, radius: f32, holes: IslandHoles) -> Div {
    div()
        .debug_selector(|| ISLANDS_CUTOUT.to_string())
        .absolute()
        .inset_0()
        .child(island_cutout::island_cutout_backdrop(color, radius, holes))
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
    styled_frame_with_holes(
        titlebar,
        content,
        surface,
        None,
        CardOpacity::uniform(surface.background.a),
        false,
    )
}

/// Like [`styled_frame`], but the split workspace shares its recorded pane
/// bounds so the cutout ground can cut every card out of the blur.
pub(crate) fn styled_frame_with_holes(
    titlebar: impl IntoElement,
    content: impl IntoElement,
    surface: FrameSurface,
    island_holes: Option<IslandHoles>,
    single_opacity: CardOpacity,
    flush_bottom: bool,
) -> Div {
    let content_area = if surface.islands {
        let gap = surface.island_gap.max(0.0);
        let top = island_top_margin(gap);
        let radius = island_corner_radius(gap);
        let mut area = div()
            .debug_selector(|| ISLANDS_FRAME.to_string())
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .pt(px(top))
            .px(px(gap))
            .pb(px(if flush_bottom { 0.0 } else { gap }));
        if surface.round_content {
            let card = div()
                .debug_selector(|| ISLANDS_CARD.to_string())
                .size_full()
                .rounded(px(radius))
                .overflow_hidden()
                .bg(surface.background)
                .child(content);
            if surface.blur {
                let holes = island_cutout::new_island_holes();
                area = area
                    .child(cutout_ground(surface.titlebar, radius, holes.clone()))
                    .child(island_cutout::record_island_hole(
                        card,
                        holes,
                        single_opacity,
                    ));
            } else {
                area = area.child(card);
            }
        } else {
            if surface.blur
                && let Some(holes) = island_holes
            {
                area = area.child(cutout_ground(surface.titlebar, radius, holes));
            }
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
    use super::super::island_cutout::{
        CardOpacity, IslandHoles, new_island_holes, record_island_hole,
    };
    use super::{
        FrameSurface, ISLAND_MARGIN, ISLANDS_CARD, ISLANDS_CUTOUT, ISLANDS_FRAME,
        cell_background_alpha, content_alpha, island_corner_radius, island_top_margin,
        settings_card_alpha, styled_frame, styled_frame_with_holes, titlebar_alpha,
    };
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyElement, Context, Hsla, InteractiveElement, IntoElement, Render, Styled, TestAppContext,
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
            island_gap: ISLAND_MARGIN,
        }
    }

    struct FrameProbe {
        surface: FrameSurface,
        holes: Option<IslandHoles>,
    }

    impl Render for FrameProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let content = div()
                .debug_selector(|| "frame-content".to_string())
                .size_full();
            let content: AnyElement = match self.holes.clone() {
                Some(holes) => record_island_hole(
                    content,
                    holes,
                    CardOpacity::uniform(self.surface.background.a),
                )
                .into_any_element(),
                None => content.into_any_element(),
            };
            let holes = self.holes.clone();
            if let Some(holes) = holes {
                styled_frame_with_holes(
                    div().h(px(BAR)).w_full(),
                    content,
                    self.surface,
                    Some(holes),
                    CardOpacity::uniform(self.surface.background.a),
                    false,
                )
            } else {
                styled_frame(div().h(px(BAR)).w_full(), content, self.surface)
            }
        }
    }

    fn probe(cx: &mut TestAppContext, surface: FrameSurface) -> &mut VisualTestContext {
        probe_with_holes(cx, surface, None)
    }

    fn probe_with_holes(
        cx: &mut TestAppContext,
        surface: FrameSurface,
        holes: Option<IslandHoles>,
    ) -> &mut VisualTestContext {
        cx.update(gpui_kit::init);
        let (_root, visual) = cx.add_window_view(|_, _| FrameProbe { surface, holes });
        visual.update(|window, cx| window.render_frame(cx));
        visual
    }

    fn with_gap(mut surface: FrameSurface, gap: f32) -> FrameSurface {
        surface.island_gap = gap;
        surface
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

    #[test]
    fn settings_cards_scale_their_alpha_with_the_opacity_slider() {
        assert_eq!(settings_card_alpha(false, 70), 1.0);
        assert!((settings_card_alpha(true, 70) - 0.385).abs() < 1e-6);
        assert!((settings_card_alpha(true, 0) - 0.18).abs() < 1e-6);
        assert!((settings_card_alpha(true, 100) - 0.55).abs() < 1e-6);
    }

    #[test]
    fn cell_background_alpha_covers_the_three_blur_modes() {
        assert_eq!(cell_background_alpha(false, false, 70), 255);
        assert_eq!(cell_background_alpha(false, true, 70), 255);
        assert_eq!(cell_background_alpha(true, false, 70), 0);
        assert_eq!(cell_background_alpha(true, true, 70), 179);
        assert_eq!(cell_background_alpha(true, true, 0), 1);
        assert_eq!(cell_background_alpha(true, true, 100), 254);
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

    #[test]
    fn island_gap_scales_the_top_margin_and_zero_clears_the_corners() {
        assert_eq!(island_top_margin(6.0), 2.0);
        assert_eq!(island_top_margin(12.0), 4.0);
        assert_eq!(island_top_margin(1.0), 1.0);
        assert_eq!(island_top_margin(0.0), 0.0);
        assert_eq!(island_corner_radius(6.0), 8.0);
        assert_eq!(island_corner_radius(12.0), 8.0);
        assert_eq!(island_corner_radius(0.0), 0.0);
    }

    #[gpui_kit::test]
    fn a_twelve_pixel_gap_scales_the_margins_around_the_card(cx: &mut TestAppContext) {
        let visual = probe(cx, with_gap(surface(true, true), 12.0));
        let viewport = visual.update(|window, _| window.viewport_size());
        let area = visual
            .debug_bounds(ISLANDS_FRAME)
            .expect("the islands wrapper is laid out");
        assert!((f32::from(area.origin.y) - BAR).abs() < 0.5);
        let card = visual
            .debug_bounds(ISLANDS_CARD)
            .expect("the single surface stays one rounded card");
        assert!((f32::from(card.origin.x) - 12.0).abs() < 0.5);
        assert!((f32::from(card.origin.y) - (BAR + 4.0)).abs() < 0.5);
        assert!((f32::from(card.size.width) - (f32::from(viewport.width) - 24.0)).abs() < 0.5);
        assert!(
            (f32::from(card.size.height) - (f32::from(viewport.height) - BAR - 16.0)).abs() < 0.5
        );
    }

    #[gpui_kit::test]
    fn a_zero_gap_puts_the_card_edge_to_edge(cx: &mut TestAppContext) {
        let visual = probe(cx, with_gap(surface(true, true), 0.0));
        let viewport = visual.update(|window, _| window.viewport_size());
        let card = visual
            .debug_bounds(ISLANDS_CARD)
            .expect("the single surface stays one card");
        assert!((f32::from(card.origin.x) - 0.0).abs() < 0.5);
        assert!((f32::from(card.origin.y) - BAR).abs() < 0.5);
        assert!((f32::from(card.size.width) - f32::from(viewport.width)).abs() < 0.5);
        assert!((f32::from(card.size.height) - (f32::from(viewport.height) - BAR)).abs() < 0.5);
    }

    #[gpui_kit::test]
    fn islands_blur_paints_a_cutout_ground_around_the_card(cx: &mut TestAppContext) {
        let visual = probe(cx, blurred_surface(true, true, true));
        let cutout = visual
            .debug_bounds(ISLANDS_CUTOUT)
            .expect("the blurred islands paint the cutout ground");
        let area = visual
            .debug_bounds(ISLANDS_FRAME)
            .expect("the islands frame");
        assert!((f32::from(cutout.origin.x) - f32::from(area.origin.x)).abs() < 0.5);
        assert!((f32::from(cutout.origin.y) - f32::from(area.origin.y)).abs() < 0.5);
        assert!((f32::from(cutout.size.width) - f32::from(area.size.width)).abs() < 0.5);
        assert!((f32::from(cutout.size.height) - f32::from(area.size.height)).abs() < 0.5);
        assert!(visual.debug_bounds(ISLANDS_CARD).is_some());
    }

    #[gpui_kit::test]
    fn opaque_islands_paint_no_cutout_ground(cx: &mut TestAppContext) {
        let visual = probe(cx, surface(true, true));
        assert!(
            visual.debug_bounds(ISLANDS_CUTOUT).is_none(),
            "the opaque islands keep the ground as a plain background"
        );
    }

    #[gpui_kit::test]
    fn classic_blur_paints_no_islands_cutout(cx: &mut TestAppContext) {
        let visual = probe(cx, blurred_surface(false, true, true));
        assert!(visual.debug_bounds(ISLANDS_CUTOUT).is_none());
    }

    #[gpui_kit::test]
    fn a_blurred_split_workspace_uses_the_holes_the_panes_recorded(cx: &mut TestAppContext) {
        let surface = blurred_surface(true, false, true);
        let holes = new_island_holes();
        let visual = probe_with_holes(cx, surface, Some(holes.clone()));
        assert_eq!(holes.borrow().len(), 1, "the pane recorded its bounds");
        assert!(visual.debug_bounds(ISLANDS_CUTOUT).is_some());
        assert!(visual.debug_bounds(ISLANDS_CARD).is_none());
        assert!(visual.debug_bounds("frame-content").is_some());
    }
}
