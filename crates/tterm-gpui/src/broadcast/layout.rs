//! The centered panel's size and chrome measurements.
//!
//! These mirror the WebView's `.broadcast-panel` rules: 70% of the viewport
//! capped by the gutters, at least 560 by 420 px, or the full window minus the
//! 12 px compact gutters and with 12 px padding below the 640 by 520 breakpoint.
//! The panel and its tests resolve their geometry through this module, so both
//! read the same numbers.

/// The share of the viewport the panel takes on each axis.
const PANEL_WIDTH_SHARE: f32 = 0.70;
const PANEL_HEIGHT_SHARE: f32 = 0.70;
/// The panel's minimum size in a normal window.
const PANEL_MIN_WIDTH: f32 = 560.0;
const PANEL_MIN_HEIGHT: f32 = 420.0;
/// The gap on each side between the panel and the window edge.
const PANEL_GUTTER: f32 = 16.0;
/// The panel's inner padding in a normal window.
const PANEL_PADDING: f32 = 16.0;
/// The small-window breakpoint from the stylesheet's max-width/max-height rule.
const PANEL_BREAKPOINT_WIDTH: f32 = 640.0;
const PANEL_BREAKPOINT_HEIGHT: f32 = 520.0;
/// The small-window gutter and padding.
const COMPACT_GUTTER: f32 = 12.0;
const COMPACT_PADDING: f32 = 12.0;
/// The panel's border width, radius and shadow.
pub(super) const PANEL_BORDER_WIDTH: f32 = 1.0;
pub(super) const PANEL_RADIUS: f32 = 10.0;
pub(super) const PANEL_SHADOW_Y: f32 = 18.0;
pub(super) const PANEL_SHADOW_BLUR: f32 = 25.0;
pub(super) const PANEL_SHADOW_ALPHA: f32 = 0.38;
/// The black scrim over the rest of the window.
pub(super) const BACKDROP_ALPHA: f32 = 0.45;
/// The stylesheet's `--radius` at the default root size.
pub(super) const CONTROL_RADIUS: f32 = 4.0;
/// The mode tabs' radius, one step inside `--radius`.
pub(super) const MODE_TAB_RADIUS: f32 = 2.0;
/// The share of the panel height the expanded primary-input chooser may take.
const OPTIONS_HEIGHT_SHARE: f32 = 0.22;
/// The smallest and largest heights the expanded chooser can take.
const OPTIONS_MIN_HEIGHT: f32 = 72.0;
const OPTIONS_MAX_HEIGHT: f32 = 176.0;

/// The panel's computed size and padding for one viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PanelLayout {
    /// The panel border-box width.
    pub(super) width: f32,
    /// The panel border-box height.
    pub(super) height: f32,
    /// The panel's inner padding.
    pub(super) padding: f32,
    /// Whether the small-window breakpoint applies.
    pub(super) compact: bool,
}

/// Resolves the stylesheet's panel width, height, minimums, breakpoint and
/// padding. Sizes are clamped at zero for a window smaller than its gutters.
pub(super) fn panel_layout(viewport_width: f32, viewport_height: f32) -> PanelLayout {
    let compact =
        viewport_width <= PANEL_BREAKPOINT_WIDTH || viewport_height <= PANEL_BREAKPOINT_HEIGHT;
    let (gutter, width_share, height_share, min_width, min_height) = if compact {
        (COMPACT_GUTTER, 1.0, 1.0, 0.0, 0.0)
    } else {
        (
            PANEL_GUTTER,
            PANEL_WIDTH_SHARE,
            PANEL_HEIGHT_SHARE,
            PANEL_MIN_WIDTH,
            PANEL_MIN_HEIGHT,
        )
    };
    let width = axis_size(viewport_width, width_share, min_width, gutter);
    let height = axis_size(viewport_height, height_share, min_height, gutter);
    let padding = if compact {
        compact_padding(width, height)
    } else {
        PANEL_PADDING
    };
    PanelLayout {
        width,
        height,
        padding,
        compact,
    }
}

/// The maximum height of the expanded primary-input chooser.
///
/// The chooser stays in the panel's flow, so it must leave room for the
/// panel's bottom controls on a short window instead of pushing them out.
pub(super) fn primary_options_max_height(layout: PanelLayout) -> f32 {
    let inner = (layout.height - layout.padding * 2.0 - PANEL_BORDER_WIDTH * 2.0).max(0.0);
    (layout.height * OPTIONS_HEIGHT_SHARE)
        .clamp(OPTIONS_MIN_HEIGHT, OPTIONS_MAX_HEIGHT)
        .min(inner)
}

/// One axis of the panel: the share, capped by the gutters and floored by the
/// minimum, which itself shrinks in a window smaller than the gutters.
fn axis_size(viewport: f32, share: f32, minimum: f32, gutter: f32) -> f32 {
    let cap = (viewport - gutter * 2.0).max(0.0);
    (viewport * share).min(cap).max(minimum.min(cap))
}

/// Keeps the compact padding from making the border box wider or taller than
/// the panel itself in a window smaller than the padding allows.
fn compact_padding(width: f32, height: f32) -> f32 {
    let max_horizontal = ((width - PANEL_BORDER_WIDTH * 2.0) / 2.0).max(0.0);
    let max_vertical = ((height - PANEL_BORDER_WIDTH * 2.0) / 2.0).max(0.0);
    COMPACT_PADDING.min(max_horizontal).min(max_vertical)
}
