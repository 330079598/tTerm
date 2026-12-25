//! Test access to the page's open dialogs and its editor fields.

use gpui_kit::App;

use super::TunnelPageView;
use crate::app::window::connections::tunnel_page::editor::EditorField;

impl TunnelPageView {
    /// The five text fields of the open editor, in display order.
    pub(crate) fn editor_values(
        &self,
        cx: &App,
    ) -> Option<(String, String, String, String, String)> {
        let editor = self.editor.as_ref()?;
        Some((
            editor.value(EditorField::Name, cx),
            editor.value(EditorField::BindAddress, cx),
            editor.value(EditorField::BindPort, cx),
            editor.value(EditorField::TargetHost, cx),
            editor.value(EditorField::TargetPort, cx),
        ))
    }

    /// Whether every requested secret has an answer, or `None` when closed.
    pub(crate) fn credentials_complete(&self, cx: &App) -> Option<bool> {
        self.credentials.as_ref().map(|state| state.is_complete(cx))
    }

    /// Whether a delete or reset-traffic confirmation is open.
    pub(crate) fn confirm_open(&self) -> bool {
        self.confirm.is_some()
    }
}
