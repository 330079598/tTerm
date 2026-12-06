//! The window title: the translated product title and a program's own title.

use gpui_kit::{App, Window};
use tterm_core::i18n::keys;

use super::DEFAULT_TITLE;
use super::Prototype;

/// A pending title update: either the parser's default marker, which resolves
/// in the current language, or a program-supplied title kept verbatim.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TitleUpdate {
    Default,
    Program(String),
}

/// Folds the title a session reported into the update the card applies.
pub(super) fn classify_title_update(pending: Option<String>) -> Option<TitleUpdate> {
    match pending {
        Some(title) if title == DEFAULT_TITLE => Some(TitleUpdate::Default),
        Some(title) => Some(TitleUpdate::Program(title)),
        None => None,
    }
}

impl Prototype {
    /// The window title for a tab that has not set its own.
    pub(super) fn default_window_title(&self, cx: &App) -> String {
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
    /// Render and the automation readback both use this calculation so a
    /// selected tab's title is correct before the next frame.
    pub(super) fn logical_window_title(&self, cx: &App) -> String {
        let active = self.tabs.active();
        if active.has_custom_title() {
            return active.saved().title.trim().to_owned();
        }
        active
            .program_title
            .borrow()
            .clone()
            .unwrap_or_else(|| self.default_window_title(cx))
    }

    /// Applies `title` to the platform window when it changed.
    pub(super) fn apply_window_title(&mut self, window: &mut Window, title: String) {
        if self.current_title != title {
            window.set_window_title(&title);
            self.current_title = title;
        }
    }
}
