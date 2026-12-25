//! The settings page and live settings updates.

pub(in crate::app::window) mod live_settings;
pub(in crate::app::window) mod settings_events;
pub(in crate::app::window) mod settings_page;
#[cfg(all(debug_assertions, feature = "automation"))]
pub(in crate::app) mod settings_page_capture;
#[cfg(test)]
pub(in crate::app::window) mod settings_page_tests;
