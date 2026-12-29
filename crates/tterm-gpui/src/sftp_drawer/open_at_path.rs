//! Opening the SFTP drawer directly at a path from a UI handoff.

use gpui_kit::{Context, Window};
use tterm_core::core::session::types::PtyConnectionOptions;

use super::panel::SftpDrawerView;

impl SftpDrawerView {
    /// Opens this drawer on `tab_id` at `path`, optionally taking keyboard
    /// focus when the window is active.
    pub(crate) fn open_at_path(
        &mut self,
        tab_id: String,
        connection: PtyConnectionOptions,
        path: String,
        focus_drawer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.sync_tab(Some((tab_id.clone(), connection.clone())), cx);
        if !self.controller.open_at_path(&tab_id, connection, &path) {
            return Err("The SFTP path could not be opened.".to_string());
        }
        if focus_drawer {
            self.focus.focus(window, cx);
        }
        cx.notify();
        Ok(())
    }
}
