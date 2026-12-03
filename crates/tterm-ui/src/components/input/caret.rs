//! Thicker high-contrast caret overlay for single-line inputs.
//!
//! `gpui-base` fixes its built-in caret width at 1 logical pixel (`CURSOR_WIDTH`).
//! This overlay suppresses that 1 px quad for the current frame right before
//! paint and draws a crisp 2 px device-pixel-snapped caret at the exact
//! prepainted caret geometry, using the same 500 ms blink / 300 ms typing-pause
//! cadence.

use std::time::Duration;

use crate::caret_color;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use gpui_kit::base::input::{CursorBlink, InputEditorStyle};
use gpui_kit::component::input::InputState;
use gpui_kit::component::theme::Theme as ToolkitTheme;
use gpui_kit::{
    AnyWindowHandle, App, Bounds, Context, Entity, Focusable as _, IntoElement, Pixels,
    SharedString, Styled as _, Task, Window, canvas, fill, point, px, size,
};

/// Logical width of the custom single-line input caret.
pub const CARET_WIDTH: f32 = 2.0;

const TYPING_PAUSE: Duration = Duration::from_millis(300);

/// Per-input blink timer state kept in window-keyed state.
#[derive(Default)]
struct CaretBlink {
    active: bool,
    visible: bool,
    last_selection: (usize, usize),
    last_value: SharedString,
    epoch: usize,
    task: Option<Task<()>>,
}

impl CaretBlink {
    /// Synchronizes blink state with the current frame's focus and edit state,
    /// returning whether the caret should be painted on this frame.
    fn sync(
        &mut self,
        active: bool,
        selection: (usize, usize),
        value: SharedString,
        policy: CursorBlink,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        if !active {
            if self.active || self.visible || self.task.is_some() {
                self.active = false;
                self.visible = false;
                self.epoch = self.epoch.wrapping_add(1);
                self.task = None;
            }
            return false;
        }

        let became_active = !self.active;
        let changed = self.last_selection != selection || self.last_value != value;
        self.active = true;
        self.last_selection = selection;
        self.last_value = value;

        if became_active || changed {
            self.visible = true;
            self.epoch = self.epoch.wrapping_add(1);
            let pause = if changed && !became_active {
                TYPING_PAUSE
            } else {
                Duration::ZERO
            };
            self.schedule_blink(policy, pause, window, cx);
        } else if policy.interval().is_none() {
            self.visible = true;
            self.task = None;
        }

        self.visible
    }

    fn schedule_blink(
        &mut self,
        policy: CursorBlink,
        initial_pause: Duration,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let Some(interval) = policy.interval() else {
            self.task = None;
            return;
        };
        let idle_timeout = policy.idle_timeout();
        let epoch = self.epoch;
        self.task = Some(cx.spawn(async move |this, cx| {
            let mut elapsed = Duration::ZERO;
            if !initial_pause.is_zero() {
                cx.background_executor().timer(initial_pause).await;
                elapsed += initial_pause;
            }
            loop {
                cx.background_executor().timer(interval).await;
                elapsed += interval;
                let keep_going = this
                    .update(cx, |blink, cx| {
                        if !blink.active || blink.epoch != epoch {
                            return false;
                        }
                        if idle_timeout.is_some_and(|limit| elapsed >= limit) {
                            blink.visible = true;
                            let _ = window.update(cx, |_, window, _| window.refresh());
                            return false;
                        }
                        blink.visible = !blink.visible;
                        window.update(cx, |_, window, _| window.refresh()).is_ok()
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}

/// Snaps the caret's x origin and width to whole device pixels so a 2 px bar
/// paints crisply at every display scale factor.
pub(crate) fn snapped_caret_bounds(
    bounds: Bounds<Pixels>,
    width: Pixels,
    scale_factor: f32,
) -> Bounds<Pixels> {
    let x = (bounds.origin.x * scale_factor).round() / scale_factor;
    let width = (width * scale_factor).round().max(px(1.0)) / scale_factor;
    Bounds::new(point(x, bounds.origin.y), size(width, bounds.size.height))
}

/// Resolves the snapped caret rectangle from a prepainted input state, returning
/// `None` when the caret is outside the input's horizontal viewport.
pub(crate) fn resolve_caret_bounds(
    state: &InputState,
    scale_factor: f32,
) -> Option<Bounds<Pixels>> {
    let geometry = state.prepaint_caret_geometry()?;
    let mut caret = geometry.cursor_bounds();
    caret.origin.y += geometry.scroll_offset().y;
    let viewport = geometry.input_bounds();
    if caret.left() < viewport.left() - px(1.0) || caret.left() > viewport.right() {
        return None;
    }
    Some(snapped_caret_bounds(caret, px(CARET_WIDTH), scale_factor))
}

/// Paints a thicker, high-contrast caret over a sibling `Input` element.
///
/// Must be placed as an `.absolute().inset_0()` sibling *after* `Input::new(state)`
/// inside a `.relative()` container so its prepaint runs after `TextElement`'s
/// prepaint and before `TextElement`'s paint.
pub fn caret_overlay(state: &Entity<InputState>, theme: Theme, disabled: bool) -> impl IntoElement {
    let state = state.clone();
    let color = caret_color(theme);
    canvas(
        move |_bounds, window: &mut Window, cx: &mut App| {
            let (focused, selection, value, caret_bounds) = {
                let read = state.read(cx);
                let focused = read.focus_handle(cx).is_focused(window);
                let range = read.selected_range();
                (
                    focused,
                    (range.start, range.end),
                    read.value(),
                    resolve_caret_bounds(read, window.scale_factor()),
                )
            };
            let active = focused && !disabled && window.is_window_active();
            if active {
                // Suppress gpui-base's 1 px caret for this paint pass so only
                // the 2 px overlay is drawn; Input::render restores the full
                // projected style on the next frame.
                let colors = theme.colors;
                state.update(cx, |state, _| {
                    state.set_editor_style(InputEditorStyle {
                        foreground: hsla(colors.foreground, 1.0),
                        muted_foreground: hsla(colors.muted_foreground, 1.0),
                        background: hsla(colors.background, 1.0),
                        border: hsla(colors.border, 1.0),
                        selection: hsla(colors.primary, 0.3),
                        caret: gpui_kit::transparent_black(),
                        ..InputEditorStyle::default()
                    });
                });
            }

            let blink = window.use_keyed_state(
                ("tterm-input-caret-blink", state.entity_id()),
                cx,
                |_, _| CaretBlink::default(),
            );
            let policy = cx
                .try_global::<ToolkitTheme>()
                .map(|toolkit| toolkit.cursor_blink)
                .unwrap_or_default();
            let window_handle = window.window_handle();
            let visible = blink.update(cx, |blink, cx| {
                blink.sync(active, selection, value, policy, window_handle, cx)
            });

            if active && visible {
                caret_bounds
            } else {
                None
            }
        },
        move |_bounds, caret_bounds: Option<Bounds<Pixels>>, window: &mut Window, _cx: &mut App| {
            if let Some(bounds) = caret_bounds {
                window.paint_quad(fill(bounds, color));
            }
        },
    )
    .absolute()
    .inset_0()
}
