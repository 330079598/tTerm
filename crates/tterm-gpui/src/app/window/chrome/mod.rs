//! Window chrome, appearance and transient feedback.

pub(in crate::app::window) mod live_theme;
pub(in crate::app::window) mod motion;
pub(in crate::app::window) mod nudge;
pub(in crate::app::window) mod title;
pub(in crate::app::window) mod titlebar_buttons;
pub(in crate::app) mod toast;

#[cfg(test)]
mod titlebar_buttons_tests;
