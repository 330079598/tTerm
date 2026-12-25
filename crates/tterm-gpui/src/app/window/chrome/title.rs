//! The window title: the product's own name, or the active tab's label.

use gpui_kit::{App, Window};
use tterm_core::i18n::keys;

use super::super::{DEFAULT_TITLE, Prototype};

impl Prototype {
    /// The window title for a tab that has no label of its own.
    pub(in crate::app::window) fn default_window_title(&self, cx: &App) -> String {
        let locale = self.ui.locale.read(cx);
        let title = match locale.text(keys::APP_TITLE) {
            Ok(title) => title,
            Err(error) => {
                eprintln!("tterm-gpui: failed to translate the window title: {error}");
                return DEFAULT_TITLE.to_string();
            }
        };
        let subtitle = match locale.text(keys::APP_SUBTITLE) {
            Ok(subtitle) => subtitle,
            Err(error) => {
                eprintln!("tterm-gpui: failed to translate the window subtitle: {error}");
                return title;
            }
        };
        format!("{title} — {subtitle}")
    }

    /// The title the active tab asks the platform window to show.
    ///
    /// It is the label of the active tab's card, so the window never shows a
    /// title the tab bar does not; a program's OSC 0/2 title is not its own
    /// name and so never reaches the window either.
    ///
    /// Render and the automation readback both use this calculation so a
    /// selected tab's title is correct before the next frame.
    pub(in crate::app::window) fn logical_window_title(&self, cx: &App) -> String {
        let label = self.tab_label(self.tabs.active(), self.ui.locale.read(cx));
        if label.trim().is_empty() {
            self.default_window_title(cx)
        } else {
            label
        }
    }

    /// Applies `title` to the platform window when it changed.
    pub(in crate::app::window) fn apply_window_title(
        &mut self,
        window: &mut Window,
        title: String,
    ) {
        if self.current_title != title {
            window.set_window_title(&title);
            self.current_title = title;
        }
    }
}
