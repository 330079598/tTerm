//! Writers that accept a setting without touching the user's config file.
//!
//! Tests and the settings capture build their own [`super::ConfigState`] with
//! these, so a route test can exercise a save path without writing real
//! settings. Production code always uses the strict config writers.

use std::sync::Arc;

use tterm_core::config::AppConfig;
use tterm_core::config::local_shells::LocalShell;
use tterm_core::config::local_shells_file::{SavedLocalShells, SavedShellLists};
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
use tterm_core::config::terminal_font_file::SavedTerminalFont;
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::workspace::local_shells::default_shell::default_shell_updates;
#[cfg(test)]
use tterm_core::workspace::local_shells::types::DefaultShellSettings;
use tterm_core::workspace::local_shells::types::LocalShellChoice;

#[cfg(test)]
use super::LocalShellsWriter;
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
use super::{
    CloseBehaviorWriter, DefaultProxyWriter, DefaultShellWriter, ShellListWriter,
    TerminalFontWriter, TerminalPageSaver,
};

/// Combines the legacy per-field writers into one page edit for tests and
/// captures that do not use the isolated page writer.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn composed_page_saver(
    scrollback_writer: super::ScrollbackWriter,
    font_writer: TerminalFontWriter,
) -> TerminalPageSaver {
    Arc::new(move |_previous, settings| {
        scrollback_writer(settings.scrollback_lines)?;
        let saved = font_writer(settings.family.clone(), settings.size)?;
        Ok(TerminalPageSettings {
            family: saved.family,
            size: saved.size,
            ..settings
        })
    })
}

/// A writer for tests that do not persist settings: it keeps the saved shell
/// alone and reports the platform default.
#[cfg(test)]
pub(crate) fn echo_local_shells_writer() -> LocalShellsWriter {
    Arc::new(|shell| {
        Ok(SavedLocalShells {
            local_shells: vec![shell],
            default_shell: DefaultShellSettings::default(),
        })
    })
}

/// A writer for tests and captures that do not persist settings: it keeps the
/// shells the state started with and reports the requested default.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn isolated_default_shell_writer(local_shells: Vec<LocalShell>) -> DefaultShellWriter {
    Arc::new(move |choice: LocalShellChoice| {
        Ok(SavedLocalShells {
            local_shells: local_shells.clone(),
            default_shell: default_shell_updates(&choice),
        })
    })
}

/// A writer for tests and captures that do not persist settings: it applies
/// each edit to the shell settings the state started with, so the same core
/// rules decide an edit without touching a config file.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn isolated_shell_list_writer(config: &AppConfig) -> ShellListWriter {
    let config = std::sync::Mutex::new(config.clone());
    Arc::new(move |edit| {
        let mut config = config
            .lock()
            .map_err(|_| "The isolated shell list writer was poisoned".to_string())?;
        tterm_core::config::local_shells_file::apply_shell_list_edit(&mut config, &edit)?;
        Ok(SavedShellLists::from(&*config))
    })
}

/// A writer for tests and captures that do not persist settings: it accepts
/// the requested close behavior without touching a config file.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn isolated_close_behavior_writer() -> CloseBehaviorWriter {
    Arc::new(|_| Ok(()))
}

/// A writer for tests and captures that do not persist settings: it accepts
/// the requested default proxy without touching a config file.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn isolated_default_proxy_writer() -> DefaultProxyWriter {
    Arc::new(|_| Ok(()))
}

/// A writer for tests and captures that do not persist settings: it reports
/// the requested font back without touching a config file.
#[cfg(any(test, all(debug_assertions, feature = "automation")))]
pub(super) fn echo_terminal_font_writer() -> TerminalFontWriter {
    Arc::new(|family, size| Ok(SavedTerminalFont { family, size }))
}
