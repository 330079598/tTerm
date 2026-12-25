//! Tabs: the workspace tab model, its strip, cards, menus and lifecycle.

pub(in crate::app::window) mod collapsed_panel;
#[cfg(test)]
pub(in crate::app::window) mod collapsed_panel_tests;
pub(in crate::app::window) mod drag;
pub(in crate::app::window) mod overflow;
pub(in crate::app::window) mod picker;
pub(in crate::app::window) mod state;
pub(in crate::app::window) mod strip;
pub(in crate::app::window) mod tab_actions;
pub(in crate::app::window) mod tab_card;
pub(in crate::app::window) mod tab_close_batch;
pub(in crate::app::window) mod tab_close_guard;
pub(in crate::app::window) mod tab_context_menu;
pub(in crate::app::window) mod tab_duplicate;
pub(in crate::app::window) mod tab_icons_sync;
#[cfg(test)]
pub(in crate::app::window) mod tab_lifecycle_tests;
pub(in crate::app::window) mod tab_log;
pub(in crate::app::window) mod tab_rename;
pub(in crate::app::window) mod tab_reopen;
pub(in crate::app::window) mod tab_titles;
pub(in crate::app::window) mod tab_visuals;
pub(in crate::app::window) mod template_actions;
pub(in crate::app::window) mod template_ui;
