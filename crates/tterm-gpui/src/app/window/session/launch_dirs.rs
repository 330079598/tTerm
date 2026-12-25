//! The first tabs of a launch: the restored workspace, then command-line folders.
//!
//! A folder named on the command line is opened in the configured default
//! local shell with that folder as its working directory. Folders are appended
//! after the restored tabs in the order they were named, so a launch never
//! replaces the saved workspace. A folder that does not exist is left out and
//! reported as a toast over the window.

use gpui_kit::{Context, Entity};

use super::super::super::command::{CommandSpec, TabLaunch};
use super::super::{Locale, Prototype, TabFactory, Tabs, WindowTab};
use super::session_workspace;
use super::session_workspace::launch::folder_launch;
use super::session_workspace::restore::restore_workspace;
use super::session_workspace::save::WorkspacePersistence;
use super::split_state;

/// The tab collection a window starts with, and the folders it could not open.
pub(in crate::app::window) struct StartupTabs {
    pub(in crate::app::window) tabs: Tabs<WindowTab>,
    pub(in crate::app::window) splits: split_state::SplitState,
    pub(in crate::app::window) next_saved_tab: u64,
    pub(in crate::app::window) missing_folders: Vec<String>,
    /// The restored SSH tabs that wait for saved passwords.
    pub(in crate::app::window) deferred_ssh: Vec<(usize, TabLaunch)>,
    /// The window's workspace writes, which the window keeps for its life.
    pub(in crate::app::window) persistence: WorkspacePersistence,
}

/// Restores the saved workspace, then opens one tab per openable folder.
///
/// When the command names folders and no workspace is restored, the folders
/// are the whole window; the ordinary shell tab is opened only when no folder
/// can be opened. A folder tab takes a fresh persisted id that no restored tab
/// owns, and the last folder becomes active, as a later tab normally does.
pub(in crate::app::window) fn build_startup_tabs(
    factory: &TabFactory,
    command: CommandSpec,
    workspace: session_workspace::StartupWorkspace,
    locale: &Entity<Locale>,
    cx: &mut Context<Prototype>,
) -> StartupTabs {
    let session_workspace::StartupWorkspace {
        load,
        persistence,
        restore,
        legacy,
        defer_ssh,
    } = workspace;
    let (folders, fallback) = match command {
        CommandSpec::Folders(dirs) => (dirs, CommandSpec::Shell),
        other => (Vec::new(), other),
    };
    let mut openable = Vec::new();
    let mut missing_folders = Vec::new();
    for dir in folders {
        if dir.exists() {
            openable.push(dir.path().to_string());
        } else {
            missing_folders.push(dir.path().to_string());
        }
    }

    let restored = restore
        .then(|| session_workspace::snapshot(load))
        .flatten()
        .and_then(|snapshot| restore_workspace(factory, snapshot, legacy, defer_ssh, locale, cx));
    let config = factory.config.read(cx).config().clone();
    let mut openable = openable.into_iter();
    let mut next_saved_tab = 1;
    let (mut tabs, mut splits, deferred_ssh) = match restored {
        Some(restored) => {
            next_saved_tab = restored.next_saved_tab;
            (restored.tabs, restored.splits, restored.deferred_ssh)
        }
        None => match openable.next() {
            Some(directory) => {
                let saved_id = Prototype::take_saved_id(&mut next_saved_tab, |_| false);
                let launch = folder_launch(saved_id, &directory, &config);
                let tab = factory.open_launch(1, launch, locale, cx);
                (Tabs::new(tab), split_state::SplitState::new(1), Vec::new())
            }
            None => {
                let tab = factory.open(1, fallback, locale, cx);
                next_saved_tab = 2;
                (Tabs::new(tab), split_state::SplitState::new(1), Vec::new())
            }
        },
    };

    for directory in openable {
        let saved_id = Prototype::take_saved_id(&mut next_saved_tab, |id| {
            tabs.ordered().any(|(_, tab)| tab.saved_id() == id)
        });
        let launch = folder_launch(saved_id, &directory, &config);
        tabs.push(|id| factory.open_launch(id, launch, locale, cx));
        splits.open(tabs.active_id());
    }

    StartupTabs {
        tabs,
        splits,
        next_saved_tab,
        missing_folders,
        deferred_ssh,
        persistence,
    }
}
