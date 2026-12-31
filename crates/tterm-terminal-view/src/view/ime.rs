//! Terminal text services expose only the caret and transient preedit.

use super::TerminalView;
use super::composition::{PreeditPaint, PreeditRequest, TRANSIENT_HIDE, utf16_to_byte};
use super::font::SCROLLBAR_GUTTER;
use gpui_kit::{
    Bounds, ClipboardItem, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window,
    point, px, size,
};
use std::borrow::Cow;
use std::ops::Range;
use tterm_terminal::terminal::Scroll;

/// The candidate-window geometry the platform last received.
///
/// Every field takes part in equality: moving the candidate window, moving the
/// caret inside the preedit, or crossing a display scale all change the
/// coordinates the operating system should use.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CandidateGeometry {
    /// The caret cell the candidate window is anchored to.
    pub(super) bounds: Bounds<Pixels>,
    /// The width of the shaped preedit underline.
    pub(super) preedit_width: Pixels,
    /// The display scale the coordinates were computed for.
    pub(super) scale_factor: f32,
    /// The selected UTF-16 clause inside the preedit.
    pub(super) selected: Range<usize>,
    /// The painted preedit origin, after right-edge clamping.
    pub(super) origin: Point<Pixels>,
}

impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        *adjusted = Some(0..0);
        Some(String::new())
    }
    fn selected_text_range(
        &mut self,
        _ignore_disabled: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // While composing, the selected clause is the real caret. Platforms
        // use it to place candidate windows next to the clause being edited
        // rather than at the start of the preedit.
        let range = if self.composition.active() {
            self.composition.selected.clone()
        } else {
            0..0
        };
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }
    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composition
            .active()
            .then(|| 0..self.composition.text.encode_utf16().count())
    }
    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ime_confirm = false;
        self.composition.clear();
        self.preedit = None;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        self.invalidate(cx);
    }
    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composition.ime_disabled {
            return;
        }
        if text.is_empty() {
            // Windows sends an empty commit to end or cancel a composition,
            // and Linux does the same. Cancelling must leave the user's
            // selection, scroll position and the PTY untouched.
            self.ime_confirm = false;
            self.composition.clear();
            self.preedit = None;
            window.notify_text_input_changed(&self.focus_handle);
            window.invalidate_character_coordinates();
            self.invalidate(cx);
            return;
        }
        self.ime_confirm &= self.composition.active();
        self.composition.clear();
        self.preedit = None;
        self.terminal.clear_selection();
        self.terminal.scroll(Scroll::Bottom);
        // Dictation and multi-line IME commits separate lines with `\n` or
        // `\r\n`; the model and the shell expect a bare CR.
        self.note_explicit_cursor_input(cx.background_executor().now());
        self.send_bytes(normalize_commit(text).as_bytes(), cx);
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        self.invalidate(cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composition.ime_disabled {
            return;
        }
        self.ime_confirm = false;
        if !text.is_empty()
            && !self.composition.active()
            && let Some(frame) = &self.last_frame
        {
            self.composition.sync_cursor(
                &self.terminal,
                &frame.snapshot,
                cx.background_executor().now(),
            );
        }
        self.composition.update(text, selected);
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        self.invalidate(cx);
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let frame = self.last_frame.as_ref()?;
        if self.output_pending && !self.composition.active() {
            self.composition.sync_cursor(
                &self.terminal,
                &frame.snapshot,
                cx.background_executor().now(),
            );
        }
        let mut bounds =
            self.composition
                .candidate_bounds(&frame.snapshot, self.input_origin?, frame.metrics);
        if let Some(preedit) = self.preedit.as_ref()
            && preedit.line.text.as_ref() == self.composition.text.as_str()
        {
            let start = utf16_to_byte(&self.composition.text, range.start);
            let start_x = preedit.line.x_for_index(start);
            // The painted preedit may have been slid left to stay on screen;
            // candidate rectangles have to follow it, not the unclamped grid.
            bounds.origin = point(preedit.bounds.origin.x + start_x, preedit.bounds.origin.y);
            if range.end > range.start {
                let end = utf16_to_byte(&self.composition.text, range.end);
                let end_x = preedit.line.x_for_index(end);
                bounds.size.width = (end_x - start_x).max(px(1.));
            }
        }
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        self.ime_confirm = false;
        self.composition.clear();
        self.preedit = None;
        if let Some(text) = item.text() {
            self.insert_text(&text, window, cx);
        }
        window.notify_text_input_changed(&self.focus_handle);
    }
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.visible && !self.composition.ime_disabled
    }
}

/// Rewrites a committed IME string to the terminal's CR line ending.
///
/// `\r\n` counts as one return, `\n` becomes a single `\r`, and a lone `\r` is
/// kept as it is.
fn normalize_commit(text: &str) -> Cow<'_, str> {
    if !text.contains('\n') {
        return Cow::Borrowed(text);
    }
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                normalized.push('\r');
            }
            '\n' => normalized.push('\r'),
            other => normalized.push(other),
        }
    }
    Cow::Owned(normalized)
}

/// The part of the pane a preedit overlay may cover.
///
/// The frame paints the scrollbar inside the content rectangle, so the mask
/// also gives up the gutter while it is visible.
fn ime_clip_bounds(content: Bounds<Pixels>, has_scrollbar: bool) -> Bounds<Pixels> {
    let gutter = if has_scrollbar && content.size.width >= px(SCROLLBAR_GUTTER) {
        px(SCROLLBAR_GUTTER)
    } else {
        px(0.)
    };
    Bounds {
        origin: content.origin,
        size: size(content.size.width - gutter, content.size.height),
    }
}

impl TerminalView {
    /// Whether an IME composition currently owns the preedit.
    pub fn is_composing(&self) -> bool {
        self.composition.active()
    }

    /// Whether the platform input method may intercept text input for this view.
    pub fn text_input_enabled(&self) -> bool {
        !self.composition.ime_disabled
    }

    /// Enables or disables platform IME text input on this view.
    ///
    /// Disabling is used while a disconnected pane waits for a single key
    /// press to reconnect, so an active CJK IME does not intercept printable
    /// keys into a preedit candidate window. It also hides the cursor and
    /// stops blinking until text input is re-enabled.
    pub fn set_text_input_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.text_input_enabled() == enabled {
            return;
        }
        self.composition.ime_disabled = !enabled;
        if !enabled {
            self.ime_confirm = false;
            self.composition.clear();
            self.preedit = None;
            self.ime_hide_task.take();
            self.stop_blink();
        }
        self.invalidate(cx);
    }

    /// Drops an active composition without committing any text.
    ///
    /// A host calls this when a tab switch, a modal or a session reset must not
    /// leave the platform's candidate window pointed at stale preedit text.
    pub fn cancel_composition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composition.active() && !self.ime_confirm && self.preedit.is_none() {
            return;
        }
        self.ime_confirm = false;
        self.composition.clear();
        self.preedit = None;
        window.notify_text_input_changed(&self.focus_handle);
        window.invalidate_character_coordinates();
        self.invalidate(cx);
    }

    pub(super) fn prepare_ime(
        &mut self,
        data: &std::sync::Arc<super::frame::FrameData>,
        content: Bounds<Pixels>,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let candidate = self
            .composition
            .candidate_bounds(&data.snapshot, origin, data.metrics);
        let clip_bounds = ime_clip_bounds(content, data.snapshot.history_size() > 0);
        let preedit = if self.composition.active() {
            self.composition
                .paint_bounds(&data.snapshot, origin, data.metrics)
                .map(|bounds| {
                    PreeditPaint::new(
                        PreeditRequest {
                            text: self.composition.text.clone(),
                            selected: self.composition.selected.clone(),
                            bounds,
                            content,
                            clip_bounds,
                            fonts: &self.fonts,
                            metrics: data.metrics,
                            palette: self.palette.clone(),
                        },
                        window,
                    )
                })
        } else {
            None
        };
        self.preedit = preedit;
        let paint_origin = self
            .preedit
            .as_ref()
            .map_or(candidate.origin, |preedit| preedit.bounds.origin);
        let geometry = CandidateGeometry {
            bounds: candidate,
            preedit_width: self
                .preedit
                .as_ref()
                .map_or(gpui_kit::px(0.), |preedit| preedit.line.width()),
            scale_factor: window.scale_factor(),
            selected: self.composition.selected.clone(),
            origin: paint_origin,
        };
        if self.ime_geometry.as_ref() != Some(&geometry) {
            self.ime_geometry = Some(geometry);
            self.stats.ime_geometry_updates = self.stats.ime_geometry_updates.saturating_add(1);
            window.invalidate_character_coordinates();
        }
        self.schedule_ime_hide(window, cx);
    }

    /// Arms the wake-up that re-anchors a composition after a transient hide.
    ///
    /// A hide that already outlived [`TRANSIENT_HIDE`] needs no timer: the
    /// anchor is final, and refocusing must not spawn a redundant one.
    fn schedule_ime_hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let Some(since) = self.composition.hidden_since else {
            self.ime_hide_task.take();
            return;
        };
        let elapsed = now.saturating_duration_since(since);
        if elapsed >= TRANSIENT_HIDE {
            self.ime_hide_task.take();
            return;
        }
        let running = self
            .ime_hide_task
            .as_ref()
            .is_some_and(|task| !task.is_ready());
        if running {
            return;
        }
        let remaining = TRANSIENT_HIDE.saturating_sub(elapsed);
        self.ime_hide_task = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor().timer(remaining).await;
            let _ = cx.update(|_, cx| {
                view.update(cx, |view, cx| {
                    view.invalidate(cx);
                })
            });
        }));
    }
}
