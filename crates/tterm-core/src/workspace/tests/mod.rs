//! Specification tests transcribed from `src/lib/*.test.ts`.

mod app_navigation;
mod closed_tabs;
mod local_tab_title;
mod pane_layout;
mod pane_navigation;
mod pane_templates;
mod persistence;
mod regex_audit;
mod remote_file_editor;
mod session_tabs;
mod tab_agent_indicator;
mod tab_attention;
mod tab_closing;
mod tab_groups;
mod tab_groups_persistence;
mod tab_icons;
mod tab_menu_actions;
mod tab_navigation;
mod tab_nudge;
mod tabs_reducer;
mod tabs_state;

use crate::workspace::tab::{Tab, TabType};

/// The pane navigation expectations recorded from the former TypeScript
/// frontend.
pub(crate) fn oracle_json() -> serde_json::Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/tauri/pane-navigation.json"
    )))
    .expect("the P1-11d1 oracle is valid JSON")
}

/// The tab state expectations recorded from the former TypeScript frontend.
pub(crate) fn oracle_11d2() -> serde_json::Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/tauri/tab-state.json"
    )))
    .expect("the P1-11d2 oracle is valid JSON")
}

pub(crate) fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

pub(crate) fn tab(id: &str, title: &str, tab_type: TabType) -> Tab {
    Tab::new(id, title, tab_type)
}
