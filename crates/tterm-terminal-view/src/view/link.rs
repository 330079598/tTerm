//! Link interaction: the hovered link, modifier clicks, underlines and tooltip.
//!
//! [`tterm_terminal::link::link_at`] owns what a link covers; this module only keeps the
//! link under the pointer, so a press can be paired with a release on the same
//! range and URI. Hover needs the platform's primary modifier — Command on
//! macOS and Control elsewhere — and is resolved from the last prepared frame,
//! so it always matches the rows on screen.
//!
//! A modifier click on a link must not reach a program that reports the mouse:
//! the press is consumed, and every move and release that follows is swallowed
//! until the button comes up, so the program never sees a release without its
//! press. The search itself runs once per cell instead of once per pixel, so
//! dragging across a link does not repeat it.

use std::rc::Rc;

use gpui_kit::{
    Context, InteractiveElement, IntoElement, Modifiers, ParentElement, SharedString, Styled,
    Window, div, px,
};
use tterm_terminal::grid::GridPoint;
use tterm_terminal::link::{TerminalLink, link_at};
use tterm_terminal::snapshot::Snapshot;

use super::style::hsla;
use super::{PointerPolicy, TerminalView};

/// The tooltip hint shown when the platform's primary modifier is Command.
pub const LINK_HINT_COMMAND: &str = "⌘+Click to open";

/// The tooltip hint shown when the platform's primary modifier is Control.
pub const LINK_HINT_CONTROL: &str = "Ctrl+Click to open";

/// The debug selector the link tooltip is recorded under.
pub const LINK_TOOLTIP_ID: &str = "terminal-link-tooltip";

/// The longest URI the tooltip shows before it truncates it.
pub const MAX_TOOLTIP_URI_CHARS: usize = 90;

/// The space between the tooltip and the pane's corner.
const LINK_TOOLTIP_MARGIN: f32 = 8.0;

/// Opens a link the user modifier-clicked.
pub type LinkOpenHandler = Rc<dyn Fn(String, &mut Window, &mut Context<TerminalView>)>;

/// One run of cells the hovered link covers in a visible row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleLinkSpan {
    /// The screen row, counted from the top visible row.
    pub row: usize,
    /// The first column.
    pub start_col: usize,
    /// The last column, both ends included.
    pub end_col: usize,
}

/// The hovered link mapped onto the visible rows.
///
/// A link that wrapped onto several rows produces one span per row, and a link
/// that scrolled out of the viewport produces none. Painting reads the spans
/// instead of the absolute range so the underline follows the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisibleLink {
    /// One span per visible row the link covers, in reading order.
    pub spans: Vec<VisibleLinkSpan>,
}

impl VisibleLink {
    /// Intersects `link` with the rows `snapshot` shows.
    pub fn new(snapshot: &Snapshot, link: &TerminalLink) -> Self {
        let columns = snapshot.grid().columns;
        let Some(last_column) = columns.checked_sub(1) else {
            return Self::default();
        };
        let mut spans = Vec::new();
        for line in link.range.start.line..=link.range.end.line {
            let Some(row) = snapshot.screen_row(line) else {
                continue;
            };
            let start_col = if line == link.range.start.line {
                link.range.start.column
            } else {
                0
            };
            let end_col = if line == link.range.end.line {
                link.range.end.column
            } else {
                last_column
            };
            let start_col = start_col.min(last_column);
            let end_col = end_col.min(last_column);
            if start_col > end_col {
                continue;
            }
            spans.push(VisibleLinkSpan {
                row,
                start_col,
                end_col,
            });
        }
        Self { spans }
    }

    /// The span of one visible row, if the link covers it.
    pub fn row(&self, row_index: usize) -> Option<&VisibleLinkSpan> {
        self.spans.iter().find(|span| span.row == row_index)
    }

    /// Whether no visible row shows the link.
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

/// What a hover search was resolved from.
///
/// A pointer that jitters inside one cell, or a frame that reuses the same
/// snapshot, must not run the link search again, so the result is keyed on the
/// modifier state, the cell and the snapshot version that produced it.
type HoverKey = (bool, Option<GridPoint>, u64);

/// The view's link interaction state.
#[derive(Debug, Default)]
pub(super) struct LinkState {
    /// The cell the pointer is over, in absolute grid coordinates.
    pointer: Option<GridPoint>,
    /// The modifiers reported by the last pointer or modifier event.
    modifiers: Modifiers,
    /// The link the pointer hovers while the primary modifier is held.
    hovered: Option<TerminalLink>,
    /// The inputs `hovered` was resolved from.
    resolved: Option<HoverKey>,
    /// The link a left press started on and has not released yet.
    pending: Option<TerminalLink>,
}

impl LinkState {
    /// The link the pointer hovers, if any.
    pub(super) fn hovered(&self) -> Option<&TerminalLink> {
        self.hovered.as_ref()
    }

    /// The cell the pointer is over, if it is over the grid.
    pub(super) fn pointer_cell(&self) -> Option<GridPoint> {
        self.pointer
    }

    /// Whether a link press is waiting for its release.
    pub(super) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Takes the pending link, if a press started on one.
    pub(super) fn take_pending(&mut self) -> Option<TerminalLink> {
        self.pending.take()
    }

    /// Records the link a left press started on.
    pub(super) fn set_pending(&mut self, link: TerminalLink) {
        self.pending = Some(link);
    }

    /// Stores the pointer cell the next hover search reads.
    pub(super) fn set_pointer_cell(&mut self, cell: Option<GridPoint>) {
        self.pointer = cell;
    }

    /// Stores the modifiers the next hover search reads.
    pub(super) fn set_modifiers(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
    }

    /// Whether the platform's primary link modifier is held on its own.
    ///
    /// The modifier has to be alone: a chord such as Control+Shift is a
    /// selection gesture, and Alt is the local-selection escape on macOS.
    pub(super) fn primary_modifier_held(&self, policy: &PointerPolicy) -> bool {
        Self::modifier_held(self.modifiers, policy)
    }

    /// Whether `modifiers` hold the primary link modifier on its own.
    pub(super) fn modifier_held(modifiers: Modifiers, policy: &PointerPolicy) -> bool {
        if policy.link_modifier_is_cmd {
            modifiers.platform && !modifiers.control && !modifiers.alt && !modifiers.shift
        } else {
            modifiers.control && !modifiers.platform && !modifiers.alt && !modifiers.shift
        }
    }

    /// Whether the hover has to be searched again for these inputs.
    pub(super) fn needs_resolve(
        &self,
        active: bool,
        cell: Option<GridPoint>,
        version: u64,
    ) -> bool {
        self.resolved != Some(hover_key(active, cell, version))
    }

    /// Stores one hover search and reports whether the hovered link changed.
    pub(super) fn set_hovered(
        &mut self,
        hovered: Option<TerminalLink>,
        active: bool,
        cell: Option<GridPoint>,
        version: u64,
    ) -> bool {
        self.resolved = Some(hover_key(active, cell, version));
        let changed = self.hovered != hovered;
        self.hovered = hovered;
        changed
    }

    /// Drops the hover and reports whether anything was hovered.
    pub(super) fn clear_hovered(&mut self) -> bool {
        self.resolved = None;
        self.hovered.take().is_some()
    }

    /// Drops everything a pointer leave, a hide or a reset must drop.
    pub(super) fn clear(&mut self) {
        self.pointer = None;
        self.hovered = None;
        self.resolved = None;
        self.pending = None;
    }

    /// The hint the tooltip shows next to the hovered URI.
    pub(super) fn hint(
        &self,
        configured: Option<&SharedString>,
        policy: &PointerPolicy,
    ) -> SharedString {
        match configured {
            Some(hint) => hint.clone(),
            None if policy.link_modifier_is_cmd => SharedString::from(LINK_HINT_COMMAND),
            None => SharedString::from(LINK_HINT_CONTROL),
        }
    }
}

impl TerminalView {
    /// The link the pointer hovers, if any.
    pub fn hovered_link(&self) -> Option<&TerminalLink> {
        self.link.hovered()
    }

    /// The hovered link mapped onto the last prepared frame's visible rows.
    ///
    /// Painting and the tests read this instead of the absolute range, so the
    /// underline follows a wrapped link and a link that scrolled away simply
    /// has no spans.
    pub fn visible_link(&self) -> Option<VisibleLink> {
        let frame = self.last_frame.as_ref()?;
        let link = self.link.hovered()?;
        Some(VisibleLink::new(&frame.snapshot, link))
    }

    /// The hint the tooltip shows next to the hovered URI.
    pub fn link_open_hint(&self) -> SharedString {
        self.link
            .hint(self.link_open_hint.as_ref(), &self.pointer_policy)
    }

    /// Replaces the tooltip hint, so a language switch reaches a live view.
    pub fn set_link_open_hint(&mut self, hint: SharedString, cx: &mut Context<Self>) {
        if self.link_open_hint.as_ref() == Some(&hint) {
            return;
        }
        self.link_open_hint = Some(hint);
        if self.link.hovered().is_some() {
            self.invalidate(cx);
        }
    }

    /// The tooltip text: the truncated URI and the open hint, on two lines.
    pub fn link_tooltip_text(&self) -> Option<SharedString> {
        let link = self.link.hovered()?;
        Some(SharedString::from(format!(
            "{}\n{}",
            truncated_uri(&link.uri),
            self.link_open_hint()
        )))
    }

    /// The floating hint shown while a link is hovered.
    ///
    /// It sits in the bottom-left corner of the pane, so it never covers the
    /// link itself and never depends on where the pointer happens to be.
    pub(super) fn link_tooltip(&self, link: &TerminalLink) -> impl IntoElement {
        let background = self
            .palette
            .background
            .mix(self.palette.foreground, 0.12)
            .with_alpha(255);
        let border = self.palette.bright_black.with_alpha(255);
        let foreground = self.palette.foreground.with_alpha(255);
        let hint = self.palette.foreground.with_alpha(180);
        div()
            .debug_selector(|| LINK_TOOLTIP_ID.to_string())
            .absolute()
            .left(px(LINK_TOOLTIP_MARGIN))
            .bottom(px(LINK_TOOLTIP_MARGIN))
            .max_w(px(360.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(hsla(border))
            .bg(hsla(background))
            .text_color(hsla(foreground))
            .text_size(px(11.0))
            .child(truncated_uri(&link.uri))
            .child(div().text_color(hsla(hint)).child(self.link_open_hint()))
    }

    /// Re-resolves the hover after a pointer move or a modifier change.
    ///
    /// A press owns the pointer: a pending link keeps its underline, and any
    /// other gesture keeps whatever it had until it is finished. Clearing the
    /// hover is the caller's job, because a press on plain text must still
    /// drop a stale underline.
    pub(super) fn update_link_hover(
        &mut self,
        cell: Option<GridPoint>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        self.link.set_pointer_cell(cell);
        self.link.set_modifiers(modifiers);
        let active = self.link.primary_modifier_held(&self.pointer_policy);
        let version = self
            .last_frame
            .as_ref()
            .map_or(0, |frame| frame.snapshot.version());
        if !self.link.needs_resolve(active, cell, version) {
            return;
        }
        let hovered = match (active, cell) {
            (true, Some(point)) => self.link_at(point),
            _ => None,
        };
        if self.link.set_hovered(hovered, active, cell, version) {
            self.invalidate(cx);
        }
    }

    /// Drops the hover and the pointer cell, as leaving the pane does.
    pub(super) fn clear_link_hover(&mut self, cx: &mut Context<Self>) {
        self.link.set_pointer_cell(None);
        if self.link.clear_hovered() {
            self.invalidate(cx);
        }
    }

    /// The link under an absolute grid point in the last prepared frame.
    pub(super) fn link_at(&self, point: GridPoint) -> Option<TerminalLink> {
        let frame = self.last_frame.as_ref()?;
        link_at(&frame.snapshot, point)
    }

    /// Re-resolves the hover after the modifier keys changed.
    pub(super) fn on_modifiers_changed(
        &mut self,
        event: &gpui_kit::ModifiersChangedEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.link.set_modifiers(event.modifiers);
        if self.pointer.is_pressed() || self.pointer.is_dragging_scrollbar() {
            return;
        }
        let cell = self.link.pointer_cell();
        self.update_link_hover(cell, event.modifiers, cx);
    }

    /// Drops the hover when the pointer leaves the pane.
    pub(super) fn on_hover_changed(
        &mut self,
        hovered: &bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if *hovered {
            return;
        }
        self.clear_link_hover(cx);
    }
}

/// The key one hover search is stored under.
fn hover_key(active: bool, cell: Option<GridPoint>, version: u64) -> HoverKey {
    (active, if active { cell } else { None }, version)
}

/// The URI shortened for the tooltip, which never grows with the URL.
pub(super) fn truncated_uri(uri: &str) -> SharedString {
    let mut shortened: String = uri.chars().take(MAX_TOOLTIP_URI_CHARS).collect();
    if shortened.len() < uri.len() {
        shortened.push('…');
    }
    shortened.into()
}
