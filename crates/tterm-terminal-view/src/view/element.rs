//! The terminal element delegates layout and painting to its view.

use gpui_kit::{
    App, Bounds, ContentMask, Element, ElementId, ElementInputHandler, Entity, GlobalElementId,
    InspectorElementId, LayoutId, Length, Pixels, Style, Window, relative, size,
};

use super::{TerminalView, frame::PreparedFrame, input_handler::TerminalInputHandler};

/// The custom GPUI element that draws one terminal.
pub struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    /// Wraps a view in an element.
    pub fn new(view: Entity<TerminalView>) -> Self {
        Self { view }
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = Style;
    type PrepaintState = PreparedFrame;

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
        let style = Style {
            size: size(
                Length::Definite(relative(1.0)),
                Length::Definite(relative(1.0)),
            ),
            flex_grow: 1.0,
            flex_shrink: 1.0,
            flex_basis: Length::Definite(relative(1.0)),
            ..Style::default()
        };
        (window.request_layout(style.clone(), [], cx), style)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Style,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.view
            .update(cx, |view, cx| view.prepare(bounds, window, cx))
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Style,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = self.view.read(cx);
        // A view can move from a rounded card to a square one on the next frame.
        prepaint.paint(bounds, view.background_clip.take(), window);
        let focus = view.focus_handle();
        window.handle_input(
            &focus,
            TerminalInputHandler(ElementInputHandler::new(bounds, self.view.clone())),
            cx,
        );
        let preedit = self.view.read(cx).preedit.clone();
        if let Some(preedit) = preedit {
            // The preedit may be wider than the pane or typed under a
            // scrollbar; clip it to the terminal's content rectangle instead of the full
            // element bounds so padding cannot show it.
            let mask = ContentMask {
                bounds: preedit.clip_bounds,
            };
            window.with_content_mask(Some(mask), |window| preedit.paint(window, cx));
        }
    }
}
