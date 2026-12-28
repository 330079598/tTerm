//! The two surfaces the area drags on: the saturation and lightness plane
//! and the hue strip.
//!
//! The plane is painted from three gradients rather than per pixel. In HSL a
//! colour at lightness `l` is its `l = 50 %` colour mixed with white by
//! `2l - 1` above the middle and with black by `1 - 2l` below it, and the
//! `l = 50 %` row runs linearly from grey to the pure hue in sRGB. So a
//! horizontal grey-to-hue gradient, a white fade over the top half and a black
//! fade over the bottom half reproduce the exact colours without banding.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    App, BorderStyle, Bounds, Corners, CursorStyle, DispatchPhase, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Refineable as _, SharedString,
    Style, StyleRefinement, Styled, Window, linear_color_stop, linear_gradient, point, px, quad,
    size,
};

/// The reported position: both axes as `0.0..=1.0` from the top-left.
pub(super) type PadChange = Rc<dyn Fn(f32, f32, &mut Window, &mut App)>;

/// The handle's diameter and its white rim.
const HANDLE: f32 = 14.0;
const HANDLE_RIM: f32 = 2.0;
/// The faint dark halo that keeps the white rim visible on a white plane.
const HALO: f32 = 1.0;

/// Which surface a pad paints.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PadKind {
    /// Saturation across, lightness down, for a hue in degrees.
    Plane { hue: f32 },
    /// Every hue across.
    Hue,
}

/// One draggable surface.
pub(super) struct ColorPad {
    /// Keys the drag state, so it survives re-renders of the same row.
    key: SharedString,
    kind: PadKind,
    /// The handle's position, `0.0..=1.0` on each axis.
    position: (f32, f32),
    /// The colour the handle is filled with.
    fill: Hsla,
    radius: f32,
    /// `None` while the area is disabled, so the pad paints but never drags.
    on_change: Option<PadChange>,
    style: StyleRefinement,
}

impl ColorPad {
    pub(super) fn new(
        key: SharedString,
        kind: PadKind,
        position: (f32, f32),
        fill: Hsla,
        on_change: Option<PadChange>,
    ) -> Self {
        Self {
            key,
            kind,
            position,
            fill,
            radius: 6.0,
            on_change,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for ColorPad {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Whether a drag that started on this pad is still held.
pub(super) struct PadPrepaint {
    dragging: Rc<Cell<bool>>,
    hitbox: Hitbox,
}

impl Element for ColorPad {
    type RequestLayoutState = ();
    type PrepaintState = PadPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let key = format!("tterm-color-pad-{}", self.key);
        let dragging = window
            .use_keyed_state(key, cx, |_, _| Rc::new(Cell::new(false)))
            .read(cx)
            .clone();
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        PadPrepaint { dragging, hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        match self.kind {
            PadKind::Plane { hue } => paint_plane(window, bounds, hue, self.radius),
            PadKind::Hue => paint_hue(window, bounds, self.radius),
        }
        paint_handle(window, handle_centre(bounds, self.position), self.fill);
        let Some(on_change) = self.on_change.clone() else {
            return;
        };
        let cursor = match self.kind {
            PadKind::Plane { .. } => CursorStyle::Crosshair,
            PadKind::Hue => CursorStyle::PointingHand,
        };
        window.set_cursor_style(cursor, &prepaint.hitbox);
        register_drag(
            window,
            PadDrag {
                bounds,
                hitbox: prepaint.hitbox.clone(),
                dragging: prepaint.dragging.clone(),
                on_change,
            },
        );
    }
}

/// An HSL colour from degrees and fractions.
fn hsl(hue: f32, saturation: f32, lightness: f32, alpha: f32) -> Hsla {
    Hsla {
        h: (hue / 360.0).rem_euclid(1.0),
        s: saturation,
        l: lightness,
        a: alpha,
    }
}

fn paint_plane(window: &mut Window, bounds: Bounds<Pixels>, hue: f32, radius: f32) {
    let clear = gpui_kit::transparent_black();
    let half = bounds.size.height / 2.0;
    let r = px(radius);
    window.paint_quad(quad(
        bounds,
        r,
        linear_gradient(
            90.0,
            linear_color_stop(hsl(hue, 0.0, 0.5, 1.0), 0.0),
            linear_color_stop(hsl(hue, 1.0, 0.5, 1.0), 1.0),
        ),
        px(0.0),
        clear,
        BorderStyle::default(),
    ));
    let top = Bounds::new(bounds.origin, size(bounds.size.width, half));
    window.paint_quad(quad(
        top,
        Corners {
            top_left: r,
            top_right: r,
            bottom_right: px(0.0),
            bottom_left: px(0.0),
        },
        linear_gradient(
            180.0,
            linear_color_stop(hsl(0.0, 0.0, 1.0, 1.0), 0.0),
            linear_color_stop(hsl(0.0, 0.0, 1.0, 0.0), 1.0),
        ),
        px(0.0),
        clear,
        BorderStyle::default(),
    ));
    let bottom = Bounds::new(
        point(bounds.origin.x, bounds.origin.y + half),
        size(bounds.size.width, bounds.size.height - half),
    );
    window.paint_quad(quad(
        bottom,
        Corners {
            top_left: px(0.0),
            top_right: px(0.0),
            bottom_right: r,
            bottom_left: r,
        },
        linear_gradient(
            180.0,
            linear_color_stop(hsl(0.0, 0.0, 0.0, 0.0), 0.0),
            linear_color_stop(hsl(0.0, 0.0, 0.0, 1.0), 1.0),
        ),
        px(0.0),
        clear,
        BorderStyle::default(),
    ));
}

/// The hue strip as six gradients, one per sixth of the wheel, since a
/// two-stop gradient cannot pass through every hue.
fn paint_hue(window: &mut Window, bounds: Bounds<Pixels>, radius: f32) {
    const SEGMENTS: usize = 6;
    let clear = gpui_kit::transparent_black();
    let width = f32::from(bounds.size.width) / SEGMENTS as f32;
    let r = px(radius);
    for index in 0..SEGMENTS {
        let left = f32::from(bounds.origin.x) + width * index as f32;
        // Each segment overlaps the next by a pixel so no seam shows.
        let segment = Bounds::new(
            point(px(left), bounds.origin.y),
            size(px(width + 1.0), bounds.size.height),
        );
        let corners = Corners {
            top_left: if index == 0 { r } else { px(0.0) },
            bottom_left: if index == 0 { r } else { px(0.0) },
            top_right: if index + 1 == SEGMENTS { r } else { px(0.0) },
            bottom_right: if index + 1 == SEGMENTS { r } else { px(0.0) },
        };
        let from = 60.0 * index as f32;
        window.paint_quad(quad(
            segment,
            corners,
            linear_gradient(
                90.0,
                linear_color_stop(hsl(from, 1.0, 0.5, 1.0), 0.0),
                linear_color_stop(hsl(from + 60.0, 1.0, 0.5, 1.0), 1.0),
            ),
            px(0.0),
            clear,
            BorderStyle::default(),
        ));
    }
}

/// Where the handle sits for `position` inside `bounds`.
fn handle_centre(bounds: Bounds<Pixels>, (x, y): (f32, f32)) -> Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width * x.clamp(0.0, 1.0),
        bounds.origin.y + bounds.size.height * y.clamp(0.0, 1.0),
    )
}

fn paint_handle(window: &mut Window, centre: Point<Pixels>, fill: Hsla) {
    let clear = gpui_kit::transparent_black();
    let circle = |diameter: f32| {
        Bounds::new(
            point(centre.x - px(diameter / 2.0), centre.y - px(diameter / 2.0)),
            size(px(diameter), px(diameter)),
        )
    };
    let halo = HANDLE + 2.0 * HALO;
    window.paint_quad(quad(
        circle(halo),
        px(halo / 2.0),
        hsl(0.0, 0.0, 0.0, 0.35),
        px(0.0),
        clear,
        BorderStyle::default(),
    ));
    window.paint_quad(quad(
        circle(HANDLE),
        px(HANDLE / 2.0),
        fill,
        px(HANDLE_RIM),
        hsl(0.0, 0.0, 1.0, 1.0),
        BorderStyle::default(),
    ));
}

/// The position under `at`, clamped to the pad.
pub(super) fn position_at(bounds: Bounds<Pixels>, at: Point<Pixels>) -> (f32, f32) {
    let ratio = |offset: Pixels, extent: Pixels| {
        let extent = f32::from(extent);
        if extent <= 0.0 {
            0.0
        } else {
            (f32::from(offset) / extent).clamp(0.0, 1.0)
        }
    };
    (
        ratio(at.x - bounds.origin.x, bounds.size.width),
        ratio(at.y - bounds.origin.y, bounds.size.height),
    )
}

/// What every mouse listener of one pad needs.
#[derive(Clone)]
struct PadDrag {
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    dragging: Rc<Cell<bool>>,
    on_change: PadChange,
}

impl PadDrag {
    fn report(&self, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let (x, y) = position_at(self.bounds, at);
        (self.on_change)(x, y, window, cx);
    }
}

/// A press jumps the handle under the pointer, and a held drag keeps
/// following it even outside the pad, clamped to its edges.
fn register_drag(window: &mut Window, drag: PadDrag) {
    let down = drag.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || event.button != MouseButton::Left
            || !down.hitbox.is_hovered(window)
        {
            return;
        }
        // The press goes on to the focusable frame around the pad, so a click
        // also focuses it for the arrow keys.
        down.dragging.set(true);
        down.report(event.position, window, cx);
    });
    let moved = drag.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || !moved.dragging.get() {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            moved.dragging.set(false);
            return;
        }
        moved.report(event.position, window, cx);
        cx.stop_propagation();
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture
            || event.button != MouseButton::Left
            || !drag.dragging.get()
        {
            return;
        }
        drag.dragging.set(false);
        cx.stop_propagation();
    });
}
