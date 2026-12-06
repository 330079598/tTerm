//! The host-owned context menu hook for a right-click inside the grid.
//!
//! The view reports the gesture and whether Copy has anything to copy. The
//! host owns the menu's labels, focus, dismissal and the actions, so this
//! crate keeps no dependency on a particular menu component.

use std::rc::Rc;

use super::TerminalView;
use gpui_kit::{Context, Pixels, Point, Window};

/// What the user right-clicked and where.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMenuRequest {
    /// The window-space position of the click, which is also the menu origin.
    pub position: Point<Pixels>,
    /// Whether the selection had text when the click happened.
    pub has_selection: bool,
    /// The link under the click, if a cell there belongs to one.
    ///
    /// It is resolved without the primary modifier, because a right-click
    /// never holds one; the host uses it to offer "Open Link".
    pub link_uri: Option<String>,
}

/// Opens the host's menu for this pane.
///
/// The handler runs while the view's own context is borrowed, so it must not
/// call back into the view; it records the target and opens the menu after.
pub type ContextMenuHandler =
    Rc<dyn Fn(ContextMenuRequest, &mut Window, &mut Context<TerminalView>)>;

impl TerminalView {
    /// Reports a right-click that should open the pane's context menu.
    pub(super) fn show_context_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(handler) = self.context_menu.clone() else {
            return;
        };
        let has_selection = self
            .terminal
            .selection_text()
            .is_some_and(|text| !text.is_empty());
        let link_uri = self.link_uri_at(position);
        handler(
            ContextMenuRequest {
                position,
                has_selection,
                link_uri,
            },
            window,
            cx,
        );
    }

    /// The URI of the link under a position, if one is safe to open.
    ///
    /// The snapshot is taken now instead of reusing the last frame's, so the
    /// menu names the link the user sees even if a frame is pending.
    fn link_uri_at(&self, position: Point<Pixels>) -> Option<String> {
        let (point, _) = self.pointer_cell(position)?;
        let snapshot = self.terminal.snapshot();
        tterm_terminal::link::link_at(&snapshot, point).map(|link| link.uri)
    }
}
