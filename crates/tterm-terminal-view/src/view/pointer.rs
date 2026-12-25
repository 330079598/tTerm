//! Pointer routing and selection use the frame's grid geometry.

use super::TerminalView;
use super::layout::cell_at;
use super::link::LinkState;
use super::scrollbar::{SCROLLBAR_WIDTH, ScrollbarGeometry};
use crate::input::click::{ClickCount, selection_kind};
use crate::input::mouse::{self, ButtonAction, ButtonState};
use gpui_kit::{
    Context, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Window, px,
};
use tterm_terminal::{grid::GridPoint, selection::Side};

#[derive(Default)]
pub(super) struct PointerState {
    held: Option<mouse::MouseButton>,
    selecting: bool,
    reported_press: bool,
    last_cell: Option<GridPoint>,
    /// The grab offset in logical pixels from the thumb's top edge while a
    /// scrollbar drag is active.
    ///
    /// Keeping the distance the pointer took the thumb at stops a drag from
    /// snapping the thumb under the cursor on the next move.
    scrollbar_drag: Option<f32>,
}

impl PointerState {
    /// Whether a mouse button is held down.
    ///
    /// Link hover is frozen while a press owns the pointer, so this is how a
    /// shared handler tells a fresh move from a drag.
    pub(super) fn is_pressed(&self) -> bool {
        self.held.is_some()
    }

    /// Whether the pointer is dragging the scrollbar thumb.
    ///
    /// A scrollbar drag never sets `held`, because the gutter is outside the
    /// grid and must not start a selection or a mouse report, so callers that
    /// freeze hover or smooth scrolling ask about it separately.
    pub(super) fn is_dragging_scrollbar(&self) -> bool {
        self.scrollbar_drag.is_some()
    }
}

impl TerminalView {
    pub(super) fn pointer_cell(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        let frame = self.last_frame.as_ref()?;
        let origin = self.input_origin?;
        let content = self.content_bounds()?;
        let grid = frame.grid();
        let (raw_row, column) = cell_at(content, origin, grid, &frame.metrics, position)?;
        let offset = self.smooth.offset();
        let row = if offset > px(0.0) {
            // The visible grid clips the rows in place; inside it, the rows
            // themselves are painted further down by the smooth offset.
            let y = (position.y - origin.y - offset).as_f32() / frame.metrics.cell_height;
            let row = y.floor() as i32;
            let top = i32::try_from(self.smooth.top_len()).unwrap_or(i32::MAX);
            if row < -top || row >= grid.screen_lines as i32 {
                return None;
            }
            if row < 0 && row.unsigned_abs() as usize > frame.snapshot.history_size() {
                return None;
            }
            row
        } else {
            raw_row as i32
        };
        let x = (position.x - origin.x).as_f32() / frame.metrics.cell_width;
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        Some((
            GridPoint::new(row - frame.snapshot.display_offset() as i32, column),
            side,
        ))
    }

    /// The nearest cell while a press that started inside the grid is held.
    ///
    /// A release delivered outside the pane still has to pair the button it
    /// reported or finish the selection it began. This fallback is never used
    /// for a fresh pointer position, so padding still cannot become a cell or
    /// start a mouse report.
    fn pointer_cell_clamped(&self, position: Point<Pixels>) -> Option<(GridPoint, Side)> {
        self.pointer.held?;
        let frame = self.last_frame.as_ref()?;
        let origin = self.input_origin?;
        let grid = frame.grid();
        let x = (position.x - origin.x).as_f32() / frame.metrics.cell_width;
        let y = (position.y - origin.y - self.smooth.offset()).as_f32() / frame.metrics.cell_height;
        let column = x.floor().clamp(0.0, (grid.columns - 1) as f32) as usize;
        let row = y.floor().clamp(0.0, (grid.screen_lines - 1) as f32) as i32;
        let side = if x.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        Some((
            GridPoint::new(row - frame.snapshot.display_offset() as i32, column),
            side,
        ))
    }

    /// Starts a scrollbar drag when a press lands in the gutter.
    ///
    /// A press on the thumb keeps the distance the pointer took it at, so the
    /// thumb follows the pointer instead of jumping under it. A press on the
    /// empty track is a request to bring the thumb there, so that one jumps
    /// immediately and the drag continues from its center.
    fn try_start_scrollbar_drag(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if event.button != MouseButton::Left {
            return false;
        }
        let Some(frame) = self.last_frame.as_ref() else {
            return false;
        };
        let Some(scrollbar_bounds) = self.scrollbar_bounds() else {
            return false;
        };
        let Some(origin) = self.input_origin else {
            return false;
        };
        let gutter_starts_at =
            origin.x + px(frame.grid().columns as f32 * frame.metrics.cell_width);
        if scrollbar_bounds.size.width < px(SCROLLBAR_WIDTH)
            || event.position.x < gutter_starts_at
            || event.position.x >= scrollbar_bounds.right()
            || event.position.y < scrollbar_bounds.origin.y
            || event.position.y >= scrollbar_bounds.bottom()
            || frame.snapshot.history_size() == 0
        {
            return false;
        }
        // The frame's snapshot is released before the drag mutates the view, so
        // the geometry is built from copies of the values it needs.
        let screen_lines = frame.snapshot.grid().screen_lines;
        let history_size = frame.snapshot.history_size();
        let display_offset = frame.snapshot.display_offset();
        let y = (event.position.y - scrollbar_bounds.origin.y).as_f32();
        let geometry = ScrollbarGeometry::new(
            scrollbar_bounds.size.height.as_f32(),
            screen_lines,
            history_size,
            display_offset,
        );
        self.cancel_smooth(cx);
        if geometry.contains_thumb(y) {
            self.pointer.scrollbar_drag = Some((y - geometry.top).clamp(0.0, geometry.thumb));
        } else {
            let grab_offset = geometry.thumb / 2.0;
            let target = geometry.offset_at_grab(y, grab_offset, history_size);
            self.pointer.scrollbar_drag = Some(grab_offset);
            if self.terminal.scroll_to_offset(target) {
                self.invalidate(cx);
            }
        }
        cx.stop_propagation();
        true
    }

    /// Continues a scrollbar drag, mapping the pointer row back to an offset.
    ///
    /// Every move carries the absolute pointer position, so the offset is
    /// recomputed rather than accumulated and the thumb can never drift away
    /// from the pointer when the platform coalesces or reorders moves.
    fn update_scrollbar_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) -> bool {
        let Some(grab_offset) = self.pointer.scrollbar_drag else {
            return false;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // A release outside the native window may never be delivered, so
            // the first move without the button ends the drag and lets the
            // normal hover and selection handling resume from here.
            self.pointer.scrollbar_drag = None;
            return false;
        }
        self.cancel_smooth(cx);
        let Some(frame) = self.last_frame.as_ref() else {
            return true;
        };
        let Some(scrollbar_bounds) = self.scrollbar_bounds() else {
            return true;
        };
        let screen_lines = frame.snapshot.grid().screen_lines;
        let history_size = frame.snapshot.history_size();
        let display_offset = frame.snapshot.display_offset();
        let geometry = ScrollbarGeometry::new(
            scrollbar_bounds.size.height.as_f32(),
            screen_lines,
            history_size,
            display_offset,
        );
        let y = (event.position.y - scrollbar_bounds.origin.y).as_f32();
        let target = geometry.offset_at_grab(y, grab_offset, history_size);
        if self.terminal.scroll_to_offset(target) {
            self.invalidate(cx);
        }
        true
    }

    pub(super) fn on_pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Hit-test the frame before cancelling, so a click lands on the row
        // that was actually painted at the pointer position.
        let hit = self.pointer_cell(event.position);
        if self.try_start_scrollbar_drag(event, cx) {
            return;
        }
        let Some(button) = protocol_button(event.button) else {
            self.cancel_smooth(cx);
            return;
        };
        let Some((point, side)) = hit else {
            self.cancel_smooth(cx);
            return;
        };
        self.cancel_smooth(cx);
        window.focus(&self.focus_handle, cx);
        if button == mouse::MouseButton::Left {
            // Resolving the hover first reuses the search a click on an
            // already hovered link paid for, and drops a stale underline a
            // press elsewhere would otherwise leave behind.
            self.update_link_hover(Some(point), event.modifiers, cx);
            if LinkState::modifier_held(event.modifiers, &self.pointer_policy)
                && let Some(link) = self.link.hovered().cloned()
            {
                // A modifier click belongs to the link, not to the program
                // or to a selection: consume the press and remember what it
                // started on, so the release can be paired with it.
                self.pointer.held = Some(button);
                self.pointer.last_cell = Some(point);
                self.link.set_pending(link);
                cx.stop_propagation();
                return;
            }
        }
        self.pointer.held = Some(button);
        self.pointer.last_cell = Some(point);
        let option_forces =
            self.pointer_policy.macos_option_forces_selection && event.modifiers.alt;
        let force_local = event.modifiers.shift || option_forces;
        let block = !option_forces
            && (event.modifiers.control
                || (self.pointer_policy.alt_selects_block_outside_macos && event.modifiers.alt));
        let action = mouse::button_action(self.input_modes(), force_local);
        if action == ButtonAction::Local
            && button == mouse::MouseButton::Right
            && self.context_menu.is_some()
            && (event.modifiers.shift || !self.right_click_paste)
        {
            // Shift keeps the menu available even while the program reports
            // the mouse, and an unmodified local right-click asks for it when
            // right-click paste is off. A reported unmodified right click
            // still belongs to the program above.
            self.pointer.held = None;
            self.show_context_menu(event.position, window, cx);
            cx.stop_propagation();
            return;
        }
        if action == ButtonAction::Local
            && button == mouse::MouseButton::Right
            && self.right_click_paste
            && !event.modifiers.shift
        {
            // Windows Terminal and similar clients paste on right click. A
            // reported right click still belongs to the program above, and
            // Shift keeps the context-menu gesture available.
            self.pointer.held = None;
            self.paste_from_clipboard(window, cx);
            cx.stop_propagation();
            return;
        }
        self.pointer.selecting = action == ButtonAction::Local
            && matches!(button, mouse::MouseButton::Left | mouse::MouseButton::Right);
        self.pointer.reported_press = action == ButtonAction::Report;
        if action == ButtonAction::Report {
            self.note_explicit_cursor_input(cx.background_executor().now());
            self.report_button(point, button, ButtonState::Pressed, event.modifiers, cx);
        } else if button == mouse::MouseButton::Middle {
            if self.pointer_policy.middle_click_pastes {
                self.paste_primary(window, cx);
            }
        } else if button == mouse::MouseButton::Left {
            if event.modifiers.shift && self.terminal.has_selection() {
                self.terminal.extend_selection(point, side);
            } else {
                let count = match event.click_count {
                    2 => ClickCount::Double,
                    3 => ClickCount::Triple,
                    _ => ClickCount::Single,
                };
                if let Some(kind) = selection_kind(count, block) {
                    self.terminal.select(kind, point, side);
                }
            }
            self.invalidate(cx);
        } else if self.pointer.selecting {
            self.terminal.extend_selection(point, side);
            self.invalidate(cx);
        }
        cx.stop_propagation();
    }

    pub(super) fn on_pointer_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.update_scrollbar_drag(event, cx) {
            return;
        }
        if self.pointer.is_pressed() {
            self.cancel_smooth(cx);
        }
        // A release outside the native window may not be delivered. Recover
        // from the platform's button state when the pointer returns instead.
        if event.pressed_button.is_none()
            && (self.pointer.held.is_some() || self.link.has_pending())
        {
            self.finish_pointer(event.position, event.modifiers, cx);
        }
        // A pending link swallows every move: a program that reports the
        // mouse must not see motion without the press it never received.
        if self.link.has_pending() {
            return;
        }
        let strict = self.pointer_cell(event.position);
        if self.pointer.held.is_none() {
            self.update_link_hover(strict.map(|(point, _)| point), event.modifiers, cx);
        }
        let Some((point, side)) = strict.or_else(|| self.pointer_cell_clamped(event.position))
        else {
            return;
        };
        let in_grid = strict.is_some();
        let held = self.pointer.held;
        let option_forces =
            self.pointer_policy.macos_option_forces_selection && event.modifiers.alt;
        let force_local = event.modifiers.shift || option_forces;
        let motion = if self.pointer.selecting {
            None
        } else {
            mouse::motion(self.input_modes(), held, force_local)
        };
        if let Some(motion) = motion {
            if in_grid
                && self.pointer.last_cell != Some(point)
                && let Some(bytes) =
                    mouse::encode_motion(point, motion, event.modifiers.into(), self.input_modes())
            {
                self.send_bytes(&bytes, cx);
            }
        } else if self.pointer.selecting
            || (force_local
                && matches!(
                    held,
                    Some(mouse::MouseButton::Left | mouse::MouseButton::Right)
                ))
        {
            self.terminal.extend_selection(point, side);
            self.invalidate(cx);
        }
        self.pointer.last_cell = Some(point);
    }

    pub(super) fn on_pointer_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button == MouseButton::Left && self.pointer.scrollbar_drag.is_some() {
            self.pointer.scrollbar_drag = None;
            cx.stop_propagation();
            return;
        }
        let Some(button) = protocol_button(event.button) else {
            return;
        };
        if self.link.has_pending() {
            // The release belongs to the link press, so a mouse-reporting
            // program never receives it without the press it did not get.
            self.finish_link_click(button, event.position, event.modifiers, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.pointer.held != Some(button) {
            return;
        }
        self.finish_pointer(event.position, event.modifiers, cx);
        cx.stop_propagation();
    }

    /// Opens the link a press started on when the release lands on it.
    ///
    /// The release has to resolve to the same range and URI, so a drag that
    /// leaves the link cancels cleanly instead of opening whatever it now
    /// covers.
    fn finish_link_click(
        &mut self,
        button: mouse::MouseButton,
        position: Point<Pixels>,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.link.take_pending();
        let released = if button == mouse::MouseButton::Left {
            self.pointer_cell(position)
                .and_then(|(point, _)| self.link_at(point))
        } else {
            None
        };
        if let (Some(pending), Some(released)) = (pending, released)
            && released == pending
            && let Some(open) = self.link_open.clone()
        {
            open(pending.uri, window, cx);
        }
        self.pointer = PointerState::default();
        self.refresh_after_pointer(position, modifiers, cx);
    }

    /// Re-resolves the hover where a finished gesture left the pointer.
    fn refresh_after_pointer(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let cell = self.pointer_cell(position).map(|(point, _)| point);
        self.update_link_hover(cell, modifiers, cx);
    }

    fn finish_pointer(
        &mut self,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if self.link.has_pending() {
            // The release was never delivered, so the click cannot be proven
            // to have ended on the same link; cancel instead of opening it.
            self.link.take_pending();
            self.pointer = PointerState::default();
            self.refresh_after_pointer(position, modifiers, cx);
            return;
        }
        let Some(button) = self.pointer.held else {
            return;
        };
        if let Some((point, side)) = self
            .pointer_cell(position)
            .or_else(|| self.pointer_cell_clamped(position))
        {
            if self.pointer.selecting {
                self.terminal.extend_selection(point, side);
                self.invalidate(cx);
            } else if self.pointer.reported_press {
                self.report_button(point, button, ButtonState::Released, modifiers, cx);
            }
        }
        if self.pointer.selecting {
            self.terminal.finish_selection();
            if button == mouse::MouseButton::Left {
                self.copy_selection_on_release(cx);
            }
        }
        self.pointer = PointerState::default();
        self.refresh_after_pointer(position, modifiers, cx);
    }

    pub(super) fn report_button(
        &mut self,
        point: GridPoint,
        button: mouse::MouseButton,
        state: ButtonState,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        if let Some(bytes) =
            mouse::encode_button(point, button, state, modifiers.into(), self.input_modes())
        {
            self.send_bytes(&bytes, cx);
        }
    }

    /// Pastes the primary selection for a Linux middle click.
    fn paste_primary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(primary) = self.primary.clone() else {
            return;
        };
        let Some(text) = primary(cx) else {
            return;
        };
        self.insert_text(&text, window, cx);
    }
}

fn protocol_button(button: MouseButton) -> Option<mouse::MouseButton> {
    match button {
        MouseButton::Left => Some(mouse::MouseButton::Left),
        MouseButton::Middle => Some(mouse::MouseButton::Middle),
        MouseButton::Right => Some(mouse::MouseButton::Right),
        _ => None,
    }
}
