//! The debug automation readback and explicit close entry points.
//!
//! It is compiled only into the debug automation build, so the methods below
//! exist in no shipping binary.

use gpui_kit::{App, Context, Window};

use super::super::Prototype;

impl Prototype {
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::app) fn automation_state(&self, cx: &App) -> String {
        format!("title={}", self.logical_window_title(cx))
    }

    /// The automation endpoint's explicit fixture shutdown. Production close
    /// entries use [`Self::handle_close_requested`]; captured fixtures keep
    /// this direct final-save gate so they can end without a confirmation.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::app) fn request_automation_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_close(window, cx);
    }
}
