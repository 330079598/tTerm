//! The tab lifecycle's test harness: a live workspace window and the helpers
//! every feature test drives it with.
//!
//! Each feature keeps its own tests in a sibling module, so a filter for
//! renaming, copying, reopening or closing runs exactly those.

use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{MouseButton, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection, TabType};

use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::session::session_workspace;
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::tabs::tab_close_guard::CloseKind;
use crate::app::window::*;
use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::edit_state::RemoteFileEditState;
use crate::sftp_drawer::loader::SftpDirectoryLoader;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    harness_with(cx, quiet_child())
}

fn harness_with<'a>(cx: &'a mut TestAppContext, command: CommandSpec) -> Harness<'a> {
    harness_with_config(cx, command, AppConfig::default())
}

/// A harness whose configuration, such as the tab icon settings, the test
/// chooses instead of taking the defaults.
fn harness_with_config<'a>(
    cx: &'a mut TestAppContext,
    command: CommandSpec,
    config: AppConfig,
) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, command, config, cx));
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

impl Harness<'_> {
    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> R {
        let root = self.root.clone();
        self.visual
            .update(|window, cx| root.update(cx, |workspace, cx| f(workspace, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype, &App) -> R) -> R {
        let root = self.root.clone();
        self.visual.update(|_, cx| f(root.read(cx), cx))
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, selector: &'static str) {
        self.render();
        let bounds = self
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be laid out"));
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
    }

    /// Adds a session card without going through the shell launcher, and
    /// leaves the tab that had the keyboard in front again.
    fn add_tab(&mut self) -> usize {
        self.update(|workspace, _, cx| {
            let previous = workspace.tabs.active_id();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, quiet_child(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }

    /// Adds a card that runs no process, for tests that only need a tab.
    fn add_placeholder_tab(&mut self, title: &str) -> usize {
        let title = title.to_string();
        self.update(|workspace, _, cx| {
            let previous = workspace.tabs.active_id();
            let saved_id = workspace.next_saved_id();
            let saved = Tab::new(saved_id, title, TabType::Terminal);
            let launch = TabLaunch::unsupported(saved, "A test card with no session.".to_string());
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open_launch(id, launch, &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }

    fn set_rename_value(&mut self, value: &str) {
        let value = value.to_string();
        self.update(|workspace, window, cx| {
            let input = workspace
                .ui
                .lifecycle
                .rename
                .as_ref()
                .expect("the rename dialog is open")
                .input
                .clone();
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        });
    }

    fn tab_title(&mut self, id: usize) -> String {
        self.update(|workspace, _, cx| {
            workspace
                .tabs
                .get(id)
                .expect("the tab exists")
                .display_title(workspace.ui.locale.read(cx))
        })
    }
}

/// The keystroke a person presses for `action`'s bound chord.
fn chord(workspace: &Prototype, action: KeymapActionId) -> String {
    let serialized = workspace
        .factory
        .keymap
        .chord_for(action)
        .unwrap_or_else(|| panic!("the shared keymap binds {action:?}"));
    serialized
        .replace(
            "mod+",
            if cfg!(target_os = "macos") {
                "cmd-"
            } else {
                "ctrl-"
            },
        )
        .replace('+', "-")
}

/// A saved SSH tab that is cloned without ever reaching a server.
fn ssh_tab() -> Tab {
    let mut tab = Tab::new("saved-ssh", "Production", TabType::Ssh);
    let mut connection = TabConnection::default();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    connection.set_profile_name(Some("Production".to_string()));
    connection.set_host(Some("example.com".to_string()));
    connection.set_username(Some("deploy".to_string()));
    tab.set_connection(Some(connection));
    tab
}

/// Opens a saved SSH tab as the workspace would restore it.
fn add_ssh_tab(harness: &mut Harness<'_>) -> usize {
    harness.update(|workspace, _, cx| {
        let config = workspace.factory.config.read(cx).config().clone();
        let launch = session_workspace::launch::launch_for_tab(&ssh_tab(), &config);
        workspace.tabs.push(|id| {
            workspace
                .factory
                .open_launch(id, launch, &workspace.ui.locale, cx)
        });
        let id = workspace.tabs.active_id();
        workspace.splits.open(id);
        id
    })
}

/// A drawer loader that never answers, so no server and no directory is needed.
fn idle_loader() -> SftpDirectoryLoader {
    Arc::new(|_| Box::pin(std::future::pending()))
}

/// An edit the server has not seen, as the built-in editor holds while typing.
fn dirty_edit() -> SftpDialogState {
    let mut edit = RemoteFileEditState::loading(
        "/home/user/app.log".to_string(),
        "app.log".to_string(),
        false,
    );
    edit.set_content("changed".to_string());
    SftpDialogState::RemoteFileEdit(edit)
}

/// The binding tab id the drawer and the transfer list name a card by.
fn binding_id(harness: &mut Harness<'_>, tab: usize) -> String {
    harness.update(|workspace, _, _| {
        workspace
            .tabs
            .get(tab)
            .and_then(|entry| entry.binding.as_ref())
            .map(|binding| binding.tab_id().to_string())
            .expect("the tab has a session")
    })
}

fn request_close(harness: &mut Harness<'_>, kind: CloseKind, panes: Vec<usize>) -> bool {
    harness.update(|workspace, window, cx| workspace.request_close_panes(kind, panes, window, cx))
}

fn pane_focused(harness: &mut Harness<'_>, tab: usize) -> bool {
    harness.update(|workspace, window, cx| {
        workspace
            .tabs
            .get(tab)
            .expect("the tab exists")
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window)
    })
}

mod tab_actions;
mod tab_close_guard;
mod tab_duplicate;
mod tab_rename;
mod tab_reopen;
