//! The Show all picker over a live workspace: the rows it lists, the tab each
//! one selects, and the keyboard it gives back when it closes.
//!
//! The window is the production one, wrapped in the same startup the other
//! window tests use. An editor's read and write answer from memory, so no test
//! opens a socket and no test writes a file.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Focusable as _, InputEvent as _, MouseButton, TestAppContext, VisualTestContext, px, size,
};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;

use super::*;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::session::split_session_tests::make_workspace_with;
use crate::app::window::{CommandSpec, Prototype};
use crate::sftp_drawer::controller::edit::{
    RemoteFileEditorLoad, RemoteFileEditorOperations, RemoteFileEditorSave,
};
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, SavedFileVersion};
use crate::sftp_drawer::operations::extra::{
    SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};

const WAIT: Duration = Duration::from_secs(20);

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn ssh_options() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_owned()),
        host: Some("files.example".to_owned()),
        username: Some("deploy".to_owned()),
        profile_name: Some("Production".to_owned()),
        ..PtyConnectionOptions::default()
    }
}

fn file(path: &str) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: path.rsplit('/').next().unwrap_or_default().to_owned(),
        path: path.to_owned(),
        is_dir: false,
        is_symlink: false,
        size: Some(0),
        modified_at: None,
        permissions: None,
        mode: None,
        owner: None,
        group: None,
    }
}

/// The editor's read and write, answered from memory.
///
/// `loaded` chooses between an answer and a read that never finishes, so a
/// test can look at the tab while its file is still on its way.
fn editor_operations(
    runtime: tokio::runtime::Handle,
    content: &str,
    loaded: bool,
) -> RemoteFileEditorOperations {
    let content = content.to_owned();
    let size = content.len() as u64;
    let load: RemoteFileEditorLoad = Arc::new(move |request: SftpOpenFileForEditRequest| {
        if !loaded {
            return Box::pin(std::future::pending::<Result<LoadedRemoteFile, String>>());
        }
        let content = content.clone();
        Box::pin(async move {
            let file_name = request
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            Ok(LoadedRemoteFile {
                path: request.path,
                file_name,
                content,
                modified_at: Some(1_700_000_000_000),
                size,
            })
        })
    });
    let save: RemoteFileEditorSave = Arc::new(|request: SftpSaveEditedFileRequest| {
        let size = request.content.len() as u64;
        Box::pin(async move {
            Ok(SavedFileVersion {
                modified_at: Some(1_700_000_000_001),
                size,
            })
        })
    });
    RemoteFileEditorOperations {
        load,
        save,
        runtime,
    }
}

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
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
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

    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    fn click(&mut self, selector: &str) -> bool {
        let Some(center) = self.bounds(selector).map(|bounds| bounds.center()) else {
            return false;
        };
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    /// Dispatches a primary click and reads the workspace in the same update,
    /// before the end-of-update draw can retire a wall-clock flash.
    fn click_and_read<R>(
        &mut self,
        selector: &str,
        read: impl FnOnce(&Prototype) -> R,
    ) -> Option<R> {
        let center = self.bounds(selector)?.center();
        let root = self.root.clone();
        let observed = self.visual.update(|window, cx| {
            window.dispatch_event(
                gpui_kit::MouseDownEvent {
                    position: center,
                    modifiers: Default::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(
                gpui_kit::MouseUpEvent {
                    position: center,
                    modifiers: Default::default(),
                    button: MouseButton::Left,
                    click_count: 1,
                }
                .to_platform_input(),
                cx,
            );
            read(root.read(cx))
        });
        self.render();
        Some(observed)
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.render();
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        self.render();
    }

    fn open_picker(&mut self) {
        self.update(|workspace, window, cx| workspace.open_picker(window, cx));
        self.render();
    }

    /// Renders until `id` is laid out, since the strip only learns that it
    /// overflows during the prepaint of the first frame after a resize.
    fn wait_shown(&mut self, id: &str) -> bool {
        for _ in 0..8 {
            self.visual.run_until_parked();
            if self.shown(id) {
                return true;
            }
        }
        false
    }

    /// Opens the launcher search through the plus menu's search entry.
    fn open_launcher_search(&mut self) {
        assert!(self.click("new-shell-menu"), "the plus menu opens");
        let index = self
            .visual
            .update(|window, _| {
                (0..64usize).find(|&index| {
                    window
                        .within("popup-menu")
                        .try_find(index)
                        .and_then(|choice| choice.label().map(str::to_string))
                        .as_deref()
                        == Some("Search by name, host, username, or group")
                })
            })
            .expect("the plus menu offers the launcher search");
        self.visual
            .update(|window, cx| window.within("popup-menu").click(index, cx));
        self.render();
    }

    /// Adds a session card without going through the shell launcher and
    /// leaves the tab that had the keyboard in front again.
    fn add_tab(&mut self) -> usize {
        self.update(|workspace, _, cx| {
            let previous = workspace.tabs.active_id();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.tabs.select(previous);
            id
        })
    }

    /// Opens a file in an editor tab over the session `source`.
    fn add_editor(&mut self, source: usize, path: &str, content: &str, loaded: bool) -> usize {
        let source_tab_id = self.read(|workspace, _| {
            workspace
                .tabs
                .get(source)
                .expect("the source tab exists")
                .binding
                .as_ref()
                .expect("the source tab has a session")
                .tab_id()
                .to_owned()
        });
        let operations =
            editor_operations(self._runtime._runtime.handle().clone(), content, loaded);
        let connection = ssh_options();
        let entry = file(path);
        self.update(|workspace, window, cx| {
            assert!(
                workspace.open_remote_editor_tab(
                    &source_tab_id,
                    &connection,
                    &entry,
                    operations,
                    window,
                    cx,
                ),
                "the source session opens the file"
            );
            workspace
                .remote_editors
                .active_id()
                .expect("the file opened in an editor tab")
        })
    }

    /// Waits for the editor tab `id` to take its file.
    fn wait_editor_loaded(&mut self, id: usize) {
        let deadline = Instant::now() + WAIT;
        loop {
            if self.read(|workspace, cx| {
                workspace
                    .remote_editors
                    .get(id)
                    .is_some_and(|entry| !entry.view.read(cx).is_loading())
            }) {
                self.render();
                return;
            }
            assert!(Instant::now() < deadline, "the editor should load");
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn front_tab(&mut self) -> FrontTab {
        self.read(|workspace, _| workspace.front_tab())
    }

    fn picker_open(&mut self) -> bool {
        self.read(|workspace, _| workspace.picker.is_some())
    }

    fn picker_rows(&mut self, query: &str) -> Vec<String> {
        self.read(|workspace, cx| {
            workspace
                .matching_rows(query, cx)
                .iter()
                .map(Row::selector)
                .collect()
        })
    }

    fn session_focused(&mut self, id: usize) -> bool {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.read(cx)
                .tabs
                .get(id)
                .expect("the tab exists")
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window)
        })
    }

    fn editor_focused(&mut self, id: usize) -> bool {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.read(cx)
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .editor()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        })
    }

    /// Whether the editor tab's own handle has the keyboard, which is where
    /// it goes while the file is still being read.
    fn editor_tab_focused(&mut self, id: usize) -> bool {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.read(cx)
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .has_tab_focus(window)
        })
    }

    fn editor_value(&mut self, id: usize) -> String {
        self.read(|workspace, cx| {
            workspace
                .remote_editors
                .get(id)
                .expect("the editor exists")
                .view
                .read(cx)
                .editor()
                .read(cx)
                .value()
                .to_string()
        })
    }

    fn settings_search_focused(&mut self) -> bool {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.read(cx)
                .ui
                .settings_page
                .read(cx)
                .search_focus(cx)
                .is_some_and(|focus| focus.is_focused(window))
        })
    }
}

#[gpui_kit::test]
fn lists_session_cards_editors_and_pages_in_strip_order(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.read(|workspace, _| workspace.tabs.active_id());
    let second = harness.add_tab();
    let editor = harness.add_editor(second, "/srv/app/config.toml", "key = 1\n", true);
    harness.wait_editor_loaded(editor);
    harness.update(|workspace, window, cx| {
        workspace.open_tunnel_page(window, cx);
        workspace.open_settings(window, cx);
    });
    assert_eq!(
        harness.picker_rows(""),
        [
            format!("tab-picker-card-1-{first}"),
            format!("tab-picker-card-2-{second}"),
            format!("tab-picker-card-3-remote-editor-{editor}"),
            "tab-picker-card-4-tunnels".to_owned(),
            "tab-picker-card-5-settings".to_owned(),
        ]
    );
}

#[gpui_kit::test]
fn selecting_a_row_from_the_picker_activates_that_tab(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let first = harness.read(|workspace, _| workspace.tabs.active_id());
    let second = harness.add_tab();
    let editor = harness.add_editor(second, "/srv/app/config.toml", "key = 1\n", true);
    harness.wait_editor_loaded(editor);
    assert_eq!(harness.front_tab(), FrontTab::RemoteEditor(editor));

    harness.open_picker();
    assert!(harness.shown(&format!("tab-picker-card-1-{first}")));
    let row = format!("tab-picker-card-1-{first}");
    assert!(harness.click(&row));
    assert!(!harness.picker_open(), "a row dismisses the picker");
    assert_eq!(harness.front_tab(), FrontTab::Session(first));
    assert!(harness.session_focused(first));

    harness.open_picker();
    assert!(harness.click(&format!("tab-picker-card-3-remote-editor-{editor}")));
    assert_eq!(harness.front_tab(), FrontTab::RemoteEditor(editor));
    assert!(
        harness.editor_focused(editor),
        "the editor takes the keyboard, not its source pane"
    );
    harness.type_text("x");
    assert!(harness.editor_value(editor).contains('x'));

    // Selecting the row already in front flashes the editor instead of
    // selecting it again, and the editor keeps the keyboard either way.
    harness.open_picker();
    let nudged = harness
        .click_and_read(
            &format!("tab-picker-card-3-remote-editor-{editor}"),
            |workspace| workspace.nudge.map(|(tab, _)| tab),
        )
        .flatten();
    assert_eq!(nudged, Some(FrontTab::RemoteEditor(editor)));
    assert!(!harness.picker_open());
    assert!(harness.editor_focused(editor));
}

#[gpui_kit::test]
fn dismissing_the_picker_returns_the_keyboard_to_the_editor(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let source = harness.read(|workspace, _| workspace.tabs.active_id());
    let content = "key = 1\n";
    let editor = harness.add_editor(source, "/srv/app/config.toml", content, true);
    harness.wait_editor_loaded(editor);

    harness.open_picker();
    assert!(harness.picker_open());
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(
        harness.editor_focused(editor),
        "Escape gives the keyboard back to the editor it covered"
    );
    harness.type_text("draft");
    assert!(harness.editor_value(editor).contains("draft"));

    // Re-selecting the editor's own row is a nudge, and typing still lands in
    // the editor afterwards.
    harness.open_picker();
    harness.click(&format!("tab-picker-card-2-remote-editor-{editor}"));
    harness.type_text("!");
    assert!(harness.editor_value(editor).contains('!'));
}

#[gpui_kit::test]
fn dismissing_the_picker_while_the_editor_loads_focuses_its_tab(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let source = harness.read(|workspace, _| workspace.tabs.active_id());
    let editor = harness.add_editor(source, "/srv/app/slow.log", "", false);

    harness.open_picker();
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(
        harness.editor_tab_focused(editor),
        "a file still loading has no text to focus, so its tab takes the keys"
    );
}

#[gpui_kit::test]
fn dismissing_the_picker_over_settings_returns_to_the_page_search(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.open_settings(window, cx));
    harness.open_picker();
    assert!(
        harness.shown("tab-picker-panel"),
        "the picker renders above the settings page"
    );
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(!harness.shown("tab-picker-panel"));
    assert!(
        harness.read(|workspace, _| workspace.settings_is_open()),
        "Escape closes the picker, not the settings page"
    );
    assert!(harness.settings_search_focused());
}

#[gpui_kit::test]
fn escape_dismisses_the_picker_over_port_forwarding_without_leaving_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.open_tunnel_page(window, cx));
    harness.open_picker();
    assert!(harness.shown("tab-picker-panel"));
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(!harness.shown("tab-picker-panel"));
    assert!(
        harness.read(|workspace, _| workspace.tunnel_page_is_open()),
        "Escape closes the picker, not the Port Forwarding page"
    );
}

#[gpui_kit::test]
fn tabs_show_all_opens_the_picker_over_settings_and_selects_a_session(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.visual.simulate_resize(size(px(800.0), px(640.0)));
    let first = harness.read(|workspace, _| workspace.tabs.active_id());
    for _ in 0..8 {
        harness.add_tab();
    }
    harness.update(|workspace, window, cx| workspace.open_settings(window, cx));
    assert!(harness.wait_shown("tabs-show-all"), "the strip overflows");
    assert!(harness.click("tabs-show-all"));
    assert!(
        harness.shown("tab-picker-panel"),
        "the picker renders above the settings page"
    );
    let row = format!("tab-picker-card-1-{first}");
    assert!(harness.click(&row));
    assert!(!harness.picker_open(), "a row dismisses the picker");
    assert!(
        !harness.read(|workspace, _| workspace.settings_is_open()),
        "selecting a session leaves the settings page"
    );
    assert_eq!(harness.front_tab(), FrontTab::Session(first));
    assert!(harness.session_focused(first));
}

#[gpui_kit::test]
fn tabs_show_all_opens_the_picker_over_port_forwarding_and_leaves_the_page(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    harness.visual.simulate_resize(size(px(800.0), px(640.0)));
    let first = harness.read(|workspace, _| workspace.tabs.active_id());
    for _ in 0..8 {
        harness.add_tab();
    }
    harness.update(|workspace, window, cx| {
        workspace.open_settings(window, cx);
        workspace.open_tunnel_page(window, cx);
    });
    assert!(harness.wait_shown("tabs-show-all"), "the strip overflows");
    let session_count = harness.read(|workspace, _| workspace.tabs.len());
    let settings_row = format!("tab-picker-card-{}-settings", session_count + 2);

    assert!(harness.click("tabs-show-all"));
    assert!(harness.shown("tab-picker-panel"));
    assert!(harness.shown(&settings_row));
    assert!(harness.click(&settings_row));
    assert!(!harness.picker_open(), "a row dismisses the picker");
    assert!(
        harness.read(|workspace, _| workspace.settings_is_open()),
        "the settings row activates the settings page"
    );
    assert!(harness.read(|workspace, _| !workspace.tunnel_page_is_open()));

    harness.update(|workspace, window, cx| workspace.open_tunnel_page(window, cx));
    assert!(harness.click("tabs-show-all"));
    assert!(harness.shown("tab-picker-panel"));
    assert!(harness.click(&format!("tab-picker-card-1-{first}")));
    assert!(!harness.picker_open());
    assert!(harness.read(|workspace, _| !workspace.tunnel_page_is_open()));
    assert_eq!(harness.front_tab(), FrontTab::Session(first));
    assert!(harness.session_focused(first));
}

#[gpui_kit::test]
fn launcher_search_renders_over_settings_and_escape_keeps_the_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.open_settings(window, cx));
    harness.open_launcher_search();
    assert!(harness.picker_open());
    assert!(
        harness.shown("launcher-search-panel"),
        "the launcher search renders above the settings page"
    );
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(!harness.shown("launcher-search-panel"));
    assert!(
        harness.read(|workspace, _| workspace.settings_is_open()),
        "Escape closes the launcher search, not the settings page"
    );
}

#[gpui_kit::test]
fn launcher_search_renders_over_port_forwarding_and_escape_keeps_the_page(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.update(|workspace, window, cx| workspace.open_tunnel_page(window, cx));
    harness.open_launcher_search();
    assert!(harness.picker_open());
    assert!(
        harness.shown("launcher-search-panel"),
        "the launcher search renders above the Port Forwarding page"
    );
    harness.press("escape");
    assert!(!harness.picker_open());
    assert!(!harness.shown("launcher-search-panel"));
    assert!(
        harness.read(|workspace, _| workspace.tunnel_page_is_open()),
        "Escape closes the launcher search, not the Port Forwarding page"
    );
}

#[gpui_kit::test]
fn typing_filters_by_file_name_and_path_and_enter_opens_the_editor(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let source = harness.read(|workspace, _| workspace.tabs.active_id());
    let content = "key = 1\n";
    let editor = harness.add_editor(source, "/srv/app/config.toml", content, true);
    harness.wait_editor_loaded(editor);
    // The drawer is not involved, so the editor is already in front; a
    // session card gives the picker another row to filter out.
    harness.add_tab();
    let editor_row = format!("tab-picker-card-3-remote-editor-{editor}");

    harness.open_picker();
    harness.type_text("config.toml");
    assert_eq!(harness.picker_rows("config.toml"), vec![editor_row.clone()]);
    assert!(!harness.shown(&format!("tab-picker-card-1-{source}")));
    assert!(harness.shown(&editor_row));

    // The path's folder is part of the filter too.
    harness.press("escape");
    harness.open_picker();
    harness.type_text("/srv/app");
    assert_eq!(harness.picker_rows("/srv/app"), [editor_row]);

    // Enter opens the first row that matched by itself, which is the editor.
    harness.press("enter");
    assert!(!harness.picker_open());
    assert_eq!(harness.front_tab(), FrontTab::RemoteEditor(editor));
    assert!(harness.editor_focused(editor));
    harness.type_text("typed");
    assert!(harness.editor_value(editor).contains("typed"));
}
