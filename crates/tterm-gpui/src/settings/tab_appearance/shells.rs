//! The shells the Tab icons group lists, and the two shapes their saved
//! choices take.
//!
//! The reference page keeps one shape for the icon settings; the persisted
//! config stores the shell choices in a sorted map, while the workspace model
//! the picker and the list are written against keeps them in insertion order.
//! The conversions here go through the core's own normalizer, so both shapes
//! agree on which icons and colours are valid.

use tterm_core::config::AppConfig;
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::config::tab_icons::TabIconStyle as SavedShellStyle;
use tterm_core::terminal::pty::{LocalTerminalShellNameInput, local_terminal_shell_name_service};
use tterm_core::workspace::local_shells::program_name;
use tterm_core::workspace::tab_icons::{
    TabIconConfig as WorkspaceTabIcons, TabIconStyle, normalize_tab_icon_config,
    shells_for_settings,
};

use super::TabAppearanceValues;

/// The saved choice for `shell` in the shape the picker edits.
pub(super) fn saved_shell_style(icons: &TabIconConfig, shell: &str) -> Option<TabIconStyle> {
    icons.shells.get(shell).map(|style| TabIconStyle {
        icon: style.icon.clone(),
        color: style.color.clone(),
    })
}

/// The same choice in the shape the config file stores.
pub(super) fn saved_style(style: TabIconStyle) -> SavedShellStyle {
    SavedShellStyle {
        icon: style.icon,
        color: style.color,
    }
}

/// The shells the icon list shows: this platform's own, the ones this machine
/// runs, then any other with a choice saved.
pub(super) fn shells_for_host(names: &[String], values: &TabAppearanceValues) -> Vec<String> {
    let found: Vec<Option<&str>> = names.iter().map(|name| Some(name.as_str())).collect();
    shells_for_settings(platform(), &workspace_tab_icons(&values.icons), &found)
}

/// The saved icon settings in the workspace model the shell list reads.
fn workspace_tab_icons(icons: &TabIconConfig) -> WorkspaceTabIcons {
    serde_json::to_value(icons)
        .ok()
        .map(|value| normalize_tab_icon_config(&value))
        .unwrap_or_default()
}

/// The platform whose shells the icon list starts with.
fn platform() -> &'static str {
    #[cfg(windows)]
    {
        "windows"
    }
    #[cfg(not(windows))]
    {
        std::env::consts::OS
    }
}

/// The shells this machine runs: the name of the default shell and every
/// program the user added a local shell for.
pub(super) fn found_shell_names(config: &AppConfig) -> Vec<String> {
    let mut names = Vec::new();
    let default = local_terminal_shell_name_service(LocalTerminalShellNameInput {
        shell: Some(config.terminal_shell.clone()),
        custom_path: Some(config.terminal_shell_custom_path.clone()),
    });
    names.extend(default);
    names.extend(
        config
            .local_shells
            .iter()
            .map(|shell| program_name(&shell.path)),
    );
    names
}
