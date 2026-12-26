//! The interactive rail: click to jump, drag beyond the bounds to clamp, and
//! animate the thumb with exponential damping.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::{
    App, BorderStyle, Bounds, CursorStyle, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Refineable as _, Style, StyleRefinement, Styled, Window,
    point, px, quad, size,
};

use super::{THUMB_SIZE, TRACK_HEIGHT, slider_ratio, slider_value_from_ratio};
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;

/// The callback the track reports its snapped value to.
pub(super) type ChangeCallback = Rc<dyn Fn(i32, &mut Window, &mut App)>;

/// Half the thumb diameter: the rail stops this far from either edge so the
/// thumb stays entirely inside the track bounds at both extremes.
const RAIL_INSET: f32 = THUMB_SIZE / 2.0;

/// Everything the track needs for one render, grouped to keep constructors
/// within the argument limit.
pub(super) struct TrackSpec {
    pub(super) id: &'static str,
    pub(super) value: i32,
    pub(super) low: i32,
    pub(super) high: i32,
    pub(super) step: i32,
    pub(super) disabled: bool,
    pub(super) animate_value: bool,
    pub(super) theme: Theme,
    pub(super) on_change: ChangeCallback,
}

/// Interaction and animation state kept across frames in keyed window state.
pub(super) struct TrackState {
    dragging: bool,
    hovered: bool,
    pub(super) visual_ratio: f32,
    emphasis: f32,
    last_frame: Instant,
    last_emitted: Option<i32>,
}

impl TrackState {
    pub(super) fn new(ratio: f32) -> Self {
        Self {
            dragging: false,
            hovered: false,
            visual_ratio: ratio,
            emphasis: 0.0,
            last_frame: Instant::now(),
            last_emitted: None,
        }
    }
}

/// The state prepared before painting: the persistent interaction state and
/// this frame's hitbox.
pub(super) struct TrackPrepaint {
    state: Rc<RefCell<TrackState>>,
    hitbox: Hitbox,
}

/// The rail element of a slider.
pub(super) struct SliderTrack {
    id: &'static str,
    value: i32,
    low: i32,
    high: i32,
    step: i32,
    disabled: bool,
    animate_value: bool,
    theme: Theme,
    on_change: ChangeCallback,
    style: StyleRefinement,
}

impl SliderTrack {
    pub(super) fn new(spec: TrackSpec) -> Self {
        Self {
            id: spec.id,
            value: spec.value,
            low: spec.low,
            high: spec.high,
            step: spec.step,
            disabled: spec.disabled,
            animate_value: spec.animate_value,
            theme: spec.theme,
            on_change: spec.on_change,
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for SliderTrack {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for SliderTrack {
    type RequestLayoutState = ();
    type PrepaintState = TrackPrepaint;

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
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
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
        let ratio = slider_ratio(self.value, self.low, self.high);
        let id = self.id;
        let key = format!("tterm-slider-track-{id}");
        let state = window
            .use_keyed_state(key, cx, |_, _| {
                Rc::new(RefCell::new(TrackState::new(ratio)))
            })
            .read(cx)
            .clone();
        if self.disabled {
            let mut state = state.borrow_mut();
            state.dragging = false;
            state.hovered = false;
            state.last_emitted = None;
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        TrackPrepaint { state, hitbox }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let target_ratio = slider_ratio(self.value, self.low, self.high);
        let reduced_motion = cx.reduce_motion();
        let now = Instant::now();
        let (visual_ratio, emphasis, dragging, hovered, animating) = {
            let mut state = prepaint.state.borrow_mut();
            if self.disabled {
                state.dragging = false;
                state.hovered = false;
                state.last_emitted = None;
            }
            let dt = now
                .saturating_duration_since(state.last_frame)
                .as_secs_f32()
                .clamp(0.0, 0.05);
            state.last_frame = now;
            let animating = advance_state(
                &mut state,
                target_ratio,
                self.disabled,
                dt,
                reduced_motion,
                self.animate_value,
            );
            (
                state.visual_ratio,
                state.emphasis,
                state.dragging,
                state.hovered,
                animating,
            )
        };
        if animating {
            window.request_animation_frame();
        }
        if !self.disabled {
            if dragging {
                window.set_cursor_style(CursorStyle::ClosedHand, &prepaint.hitbox);
            } else if hovered {
                window.set_cursor_style(CursorStyle::PointingHand, &prepaint.hitbox);
            }
        }
        paint_track(window, bounds, self.theme, visual_ratio, emphasis);
        if !self.disabled {
            register_drag(
                window,
                TrackInteraction {
                    bounds,
                    hitbox: prepaint.hitbox.clone(),
                    state: prepaint.state.clone(),
                    on_change: self.on_change.clone(),
                    value: self.value,
                    low: self.low,
                    high: self.high,
                    step: self.step,
                },
            );
        }
    }
}

/// Advances the value position and emphasis animation, snapping the value
/// when `animate_value` is false, and returns whether the next frame still
/// needs to be scheduled.
pub(super) fn advance_state(
    state: &mut TrackState,
    target_ratio: f32,
    disabled: bool,
    dt: f32,
    reduced_motion: bool,
    animate_value: bool,
) -> bool {
    let target_emphasis = if disabled {
        0.0
    } else if state.dragging {
        1.0
    } else if state.hovered {
        0.5
    } else {
        0.0
    };
    let mut animating = false;
    if !state.dragging {
        let diff = target_ratio - state.visual_ratio;
        if !animate_value || reduced_motion || diff.abs() < 0.002 {
            state.visual_ratio = target_ratio;
        } else {
            let blend = 1.0 - (-dt * 22.0).exp();
            state.visual_ratio += diff * blend;
            if (target_ratio - state.visual_ratio).abs() < 0.002 {
                state.visual_ratio = target_ratio;
            } else {
                animating = true;
            }
        }
    }
    let diff = target_emphasis - state.emphasis;
    if reduced_motion || diff.abs() < 0.005 {
        state.emphasis = target_emphasis;
    } else {
        let blend = 1.0 - (-dt * 18.0).exp();
        state.emphasis += diff * blend;
        if (target_emphasis - state.emphasis).abs() < 0.005 {
            state.emphasis = target_emphasis;
        } else {
            animating = true;
        }
    }
    animating
}

/// Paints the rail, progress fill, emphasis ring and thumb in one pass.
fn paint_track(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    theme: Theme,
    visual_ratio: f32,
    emphasis: f32,
) {
    let colors = theme.colors;
    let height = f32::from(bounds.size.height);
    let Some((rail_left, rail_width)) = rail_span(bounds) else {
        return;
    };
    if height <= 0.0 {
        return;
    }
    let track_top = f32::from(bounds.origin.y) + (height - TRACK_HEIGHT) / 2.0;
    let centre_y = f32::from(bounds.origin.y) + height / 2.0;
    let ratio = visual_ratio.clamp(0.0, 1.0);
    let rail_radius = px(TRACK_HEIGHT / 2.0);
    let clear = gpui_kit::transparent_black();

    let rail = Bounds::new(
        point(px(rail_left), px(track_top)),
        size(px(rail_width), px(TRACK_HEIGHT)),
    );
    window.paint_quad(quad(
        rail,
        rail_radius,
        hsla(colors.muted, 1.0),
        px(0.0),
        clear,
        BorderStyle::default(),
    ));

    let filled = rail_width * ratio;
    if filled > 0.0 {
        let fill = Bounds::new(
            point(px(rail_left), px(track_top)),
            size(px(filled), px(TRACK_HEIGHT)),
        );
        window.paint_quad(quad(
            fill,
            rail_radius,
            hsla(colors.primary, 1.0),
            px(0.0),
            clear,
            BorderStyle::default(),
        ));
    }

    let thumb_x = rail_left + filled;
    let emphasis = emphasis.clamp(0.0, 1.0);
    if emphasis > 0.01 {
        let diameter = THUMB_SIZE + 8.0 * emphasis;
        let ring = centred(thumb_x, centre_y, diameter);
        window.paint_quad(quad(
            ring,
            px(diameter / 2.0),
            hsla(colors.primary, 0.22 * emphasis),
            px(0.0),
            clear,
            BorderStyle::default(),
        ));
    }
    let diameter = THUMB_SIZE + 2.0 * emphasis;
    let thumb = centred(thumb_x, centre_y, diameter);
    window.paint_quad(quad(
        thumb,
        px(diameter / 2.0),
        hsla(colors.background, 1.0),
        px(1.0 + 0.75 * emphasis),
        hsla(colors.primary, 1.0),
        BorderStyle::default(),
    ));
}

fn centred(x: f32, y: f32, diameter: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(px(x - diameter / 2.0), px(y - diameter / 2.0)),
        size(px(diameter), px(diameter)),
    )
}

/// The captured data every mouse listener of one rail needs.
#[derive(Clone)]
struct TrackInteraction {
    bounds: Bounds<Pixels>,
    hitbox: Hitbox,
    state: Rc<RefCell<TrackState>>,
    on_change: ChangeCallback,
    value: i32,
    low: i32,
    high: i32,
    step: i32,
}

impl TrackInteraction {
    fn next_value(&self, ratio: f32) -> i32 {
        slider_value_from_ratio(ratio, self.low, self.high, self.step)
    }
}

/// The horizontal extent of the rail, inset by half the thumb at each end so
/// the thumb never overhangs the track bounds. `None` when the track has no
/// width to draw in.
fn rail_span(bounds: Bounds<Pixels>) -> Option<(f32, f32)> {
    let width = f32::from(bounds.size.width);
    if width <= 0.0 {
        return None;
    }
    let left = f32::from(bounds.origin.x);
    if width <= 2.0 * RAIL_INSET {
        return Some((left, width));
    }
    let inset = RAIL_INSET.min(width / 2.0);
    let rail_left = left + inset;
    let rail_width = (width - 2.0 * inset).max(1.0);
    Some((rail_left, rail_width))
}

/// The horizontal ratio under `x`, clamped to `0.0..=1.0`; `None` when the
/// rail has no width to divide by.
fn ratio_at(bounds: Bounds<Pixels>, x: Pixels) -> Option<f32> {
    let (rail_left, rail_width) = rail_span(bounds)?;
    let ratio = (f32::from(x) - rail_left) / rail_width;
    Some(ratio.clamp(0.0, 1.0))
}

fn register_drag(window: &mut Window, interaction: TrackInteraction) {
    register_pointer_down(window, interaction.clone());
    register_pointer_move(window, interaction.clone());
    register_pointer_up(window, interaction);
}

fn register_pointer_down(window: &mut Window, interaction: TrackInteraction) {
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        if !interaction.hitbox.is_hovered(window) && !interaction.bounds.contains(&event.position) {
            return;
        }
        let Some(ratio) = ratio_at(interaction.bounds, event.position.x) else {
            return;
        };
        let next = interaction.next_value(ratio);
        {
            let mut state = interaction.state.borrow_mut();
            state.dragging = true;
            state.hovered = true;
            state.visual_ratio = ratio;
            state.last_emitted = Some(next);
        }
        if next != interaction.value {
            (interaction.on_change)(next, window, cx);
        }
        window.prevent_default();
        cx.stop_propagation();
        window.refresh();
    });
}

fn register_pointer_move(window: &mut Window, interaction: TrackInteraction) {
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let inside = interaction.bounds.contains(&event.position);
        let hover_changed = {
            let mut state = interaction.state.borrow_mut();
            let changed = state.hovered != inside;
            state.hovered = inside;
            changed
        };
        if hover_changed {
            window.refresh();
        }
        let dragging = interaction.state.borrow().dragging;
        if !dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            {
                let mut state = interaction.state.borrow_mut();
                state.dragging = false;
                state.last_emitted = None;
            }
            window.refresh();
            cx.stop_propagation();
            return;
        }
        let Some(ratio) = ratio_at(interaction.bounds, event.position.x) else {
            return;
        };
        let next = interaction.next_value(ratio);
        let emit = {
            let mut state = interaction.state.borrow_mut();
            state.visual_ratio = ratio;
            if state.last_emitted == Some(next) {
                false
            } else {
                state.last_emitted = Some(next);
                true
            }
        };
        if emit {
            (interaction.on_change)(next, window, cx);
        }
        window.refresh();
        cx.stop_propagation();
    });
}

fn register_pointer_up(window: &mut Window, interaction: TrackInteraction) {
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        {
            let mut state = interaction.state.borrow_mut();
            if !state.dragging {
                return;
            }
            state.dragging = false;
            state.last_emitted = None;
            state.hovered = interaction.bounds.contains(&event.position);
        }
        window.refresh();
        cx.stop_propagation();
    });
}
