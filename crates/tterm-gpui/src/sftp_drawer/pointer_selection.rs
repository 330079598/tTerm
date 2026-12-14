//! Drag-to-select over the table, from
//! `src/components/SftpDrawer/useSftpPointerSelection.ts`.
//!
//! A press on a row records that row as the sweep's anchor and moving the
//! pointer onto another row selects the range between them. A press in the
//! empty space below the rows records no anchor until the pointer reaches a
//! row, so a drag that never touches one clears the selection instead. The
//! press is followed through `window.on_mouse_event` in the capture phase,
//! because the pointer leaves the row it started on as soon as it sweeps.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Bounds, Context, DispatchPhase, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Window, canvas,
};
#[cfg(test)]
use gpui_kit::{point, px};

use super::{ROW_HEIGHT, SftpDrawerView};

/// How far a press has swept across the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PointerSweep {
    /// The row the sweep started from, or `None` while a blank press has not
    /// reached a row yet.
    pub(super) anchor: Option<String>,
    /// Whether the press started below the rows rather than on one.
    pub(super) from_blank: bool,
    /// Whether the pointer has reached a row since the press. A blank press
    /// that never does clears the selection when it is released.
    pub(super) moved: bool,
}

impl PointerSweep {
    /// A press that started on `path`.
    fn from_row(path: String) -> Self {
        Self {
            anchor: Some(path),
            from_blank: false,
            moved: false,
        }
    }

    /// A press that started below the rows.
    fn from_blank() -> Self {
        Self {
            anchor: None,
            from_blank: true,
            moved: false,
        }
    }
}

/// How far a list has scrolled down, in pixels.
///
/// GPUI reports a list's scroll offset as the content's displacement inside
/// the viewport, so it is zero at the top and negative once the list scrolls
/// down. A pointer at the viewport's top sits that many pixels into the
/// content, so the sign has to turn around; a bounce past the top never
/// reaches a row behind it.
pub(super) fn scrolled_down_y(offset_y: Pixels) -> f32 {
    (-f32::from(offset_y)).max(0.0)
}

/// The row a pointer at `position` covers in a list whose viewport is
/// `bounds` and whose content has scrolled down by the non-negative
/// `scroll_y`.
///
/// This is the arithmetic the WebView does with each row's rectangle, using
/// the fixed row height `uniform_list` lays out with. A position outside the
/// viewport, or one past the last row, covers no row.
pub(super) fn row_index_at(
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
    scroll_y: f32,
    row_count: usize,
) -> Option<usize> {
    if !bounds.contains(&position) {
        return None;
    }
    let offset: f32 = (position.y - bounds.top()).into();
    let row = ((offset + scroll_y) / ROW_HEIGHT).floor();
    if row < 0.0 {
        return None;
    }
    let row = row as usize;
    (row < row_count).then_some(row)
}

impl SftpDrawerView {
    /// The canvas that measures the list and follows a press across its rows.
    ///
    /// It is painted over the list rather than inside a row, so it keeps
    /// hearing the pointer after the press leaves the row it started on, as
    /// the divider drag's tracker does for its narrow handle.
    pub(crate) fn pointer_selection_tracker(&self, cx: &mut Context<Self>) -> AnyElement {
        let room = Rc::clone(&self.list_bounds);
        let measured = Rc::clone(&room);
        let scroll = self.list_scroll.clone();
        let sweeping = cx.entity().downgrade();
        let releasing = sweeping.clone();
        canvas(
            move |bounds, _, _| measured.set(Some(bounds)),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if event.pressed_button != Some(MouseButton::Left) {
                        let _ = sweeping.update(cx, |this, _| this.end_drag_out_press());
                        return;
                    }
                    // The drag-out is advanced before the list's bounds are
                    // read, because a press that leaves the list still has to
                    // start its native drag.
                    let _ = sweeping.update(cx, |this, cx| {
                        this.advance_drag_out_press(event.position, cx);
                    });
                    let Some(bounds) = room.get() else {
                        return;
                    };
                    let scroll_y = scrolled_down_y(scroll.0.borrow().base_handle.offset().y);
                    let _ = sweeping.update(cx, |this, cx| {
                        this.sweep_to_pointer(event.position, bounds, scroll_y, cx);
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = releasing.update(cx, |this, cx| {
                        this.end_drag_out_press();
                        this.end_pointer_sweep(cx);
                    });
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// Scrolls the list by `offset` pixels, so a test can sweep rows that
    /// start below the first screen.
    #[cfg(test)]
    pub(crate) fn scroll_list_for_test(&mut self, offset: f32, cx: &mut Context<Self>) {
        // The clone keeps the list's own borrow out of the call that mutates
        // the handle's offset.
        let handle = self.list_scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(px(0.0), px(offset)));
        cx.notify();
    }

    /// Starts a sweep from the row at `path`.
    pub(crate) fn begin_row_pointer_sweep(&mut self, path: String, cx: &mut Context<Self>) {
        // A sweep and a drag-out are alternatives for the same press, so
        // starting one clears the other's pending press and suppression.
        self.drag_out.cancel();
        self.pointer_sweep = Some(PointerSweep::from_row(path));
        self.pointer_moved = false;
        cx.notify();
    }

    /// Starts a sweep from the empty space below the rows, taking the
    /// keyboard as a plain click on the list would.
    pub(crate) fn begin_blank_pointer_sweep(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A sweep and a drag-out are alternatives for the same press, so
        // starting one clears the other's pending press and suppression.
        self.drag_out.cancel();
        self.pointer_sweep = Some(PointerSweep::from_blank());
        self.pointer_moved = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Extends the active sweep to the row the pointer covers.
    ///
    /// A blank press that reaches its first row makes it the anchor and
    /// selects it; from then on every row the pointer crosses is part of the
    /// range. A press that stays on the row it started from selects nothing,
    /// so it is still just a click.
    fn sweep_to_pointer(
        &mut self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        scroll_y: f32,
        cx: &mut Context<Self>,
    ) {
        if self.pointer_sweep.is_none() {
            return;
        }
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let hovered = self
            .controller
            .with_state(&tab_id, |state| {
                let index = row_index_at(position, bounds, scroll_y, state.visible_entries.len())?;
                state
                    .visible_entries
                    .get(index)
                    .map(|entry| entry.path.clone())
            })
            .flatten();
        let Some(path) = hovered else {
            return;
        };
        let anchor = self
            .pointer_sweep
            .as_ref()
            .and_then(|sweep| sweep.anchor.clone());
        let Some(anchor) = anchor else {
            self.start_sweep_from_blank_row(path, cx);
            return;
        };
        if anchor == path {
            return;
        }
        if let Some(sweep) = self.pointer_sweep.as_mut() {
            sweep.moved = true;
        }
        self.pointer_moved = true;
        self.enter_selection_mode(cx);
        self.select_range_from_anchor(anchor, path, cx);
    }

    /// Turns a blank press that reached its first row into a sweep anchored
    /// on it, selecting that row alone until the pointer crosses another.
    fn start_sweep_from_blank_row(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(sweep) = self.pointer_sweep.as_mut() {
            sweep.anchor = Some(path.clone());
            sweep.moved = true;
        }
        self.pointer_moved = true;
        self.enter_selection_mode(cx);
        self.select_range_from_anchor(path.clone(), path, cx);
    }

    /// Ends the press: a blank sweep that never reached a row clears the
    /// selection instead, as the WebView's `stopSelection` does.
    fn end_pointer_sweep(&mut self, cx: &mut Context<Self>) {
        let Some(sweep) = self.pointer_sweep.take() else {
            return;
        };
        if sweep.from_blank && !sweep.moved {
            self.clear_blank_press_selection(cx);
        }
        cx.notify();
    }

    /// Takes the suppression a sweep or a drag-out leaves for the click that
    /// ends it.
    ///
    /// The press starts a new sweep with the flag clear, so a stale flag can
    /// never swallow a later plain click even if the ending click landed
    /// outside every row and so was never delivered. The bitwise `|` consumes
    /// both flags, so a drag-out's suppression cannot outlive the sweep's.
    pub(crate) fn take_pointer_suppression(&mut self) -> bool {
        std::mem::take(&mut self.pointer_moved) | self.drag_out.take_click_suppression()
    }
}
