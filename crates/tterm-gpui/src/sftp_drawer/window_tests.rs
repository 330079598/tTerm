//! The SFTP drawer over a live workspace window.
//!
//! Every directory in these tests is answered from memory, so no test opens a
//! socket and no test writes to an application data directory. The window is
//! the production window, wrapped in `base::Root` as the application mounts
//! it, so the title-bar button, the tab strip and the pane row are the real
//! ones.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};

use super::remote::sftp_panel::{DRAWER_OVERLAY_ID, PEEK_BACKDROP_ID};
use super::session::session_workspace;
use super::*;
use crate::app::binding::TabBinding;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::connections::connection_header::{
    HEADER_ID, RESTORE_ID, SFTP_BUTTON_ID, UNPIN_ID,
};
use crate::sftp_drawer::header::{BACK_ID, CLOSE_ID, FORWARD_ID, HIDDEN_ID, UP_ID};
use crate::sftp_drawer::loader::{SftpDirectoryLoader, SftpListRequest};
use crate::sftp_drawer::panel::{DRAWER_ID, SftpDrawerView};
use crate::sftp_drawer::path_bar::{PATH_EDIT_ID, PATH_INPUT_ID, breadcrumb_id};
use crate::sftp_drawer::state::SftpDrawerState;
use crate::sftp_drawer::table::{ERROR_ID, LIST_ID, RETRY_ID};

const START_DIR: &str = "/home/user";

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec![
            "/d".into(),
            "/q".into(),
            "/k".into(),
            "prompt".into(),
            "SFTPREADY".into(),
        ],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "/usr/bin/env",
        vec![
            "PS1=SFTPREADY".into(),
            "ENV=".into(),
            "/bin/sh".into(),
            "-i".into(),
        ],
    );
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    }
}

fn toggle_chord() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-shift-e"
    } else {
        "ctrl-shift-e"
    }
}

fn ssh_options() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        host: Some("sftp.example.invalid".to_string()),
        username: Some("user".to_string()),
        ..PtyConnectionOptions::default()
    }
}

fn make_workspace(
    runtime: &GpuiRuntime,
    events: UnboundedReceiver<AppEvent>,
    cx: &mut Context<Prototype>,
) -> Prototype {
    let config = AppConfig::default();
    let keymap = Rc::new(KeymapRouter::new(&config.keymap, cfg!(target_os = "macos")));
    let locale = cx.new(|_| Locale::new(Language::En));
    LocaleGlobal::set(cx, locale.clone());
    let handle = runtime._runtime.handle();
    let queue = state::SaveQueue::start(handle, Arc::new(|_| Ok(())));
    let geometry = cx.new(|_| WindowGeometry::new(None, Default::default(), queue));
    let config = cx.new(|_| ConfigState::new(config, handle));
    Prototype::new(
        cx,
        PrototypeStartup {
            command: test_shell(),
            workspace: session_workspace::test_startup(handle),
            sessions: Rc::new(SessionManager::new(
                runtime.services.clone(),
                Default::default(),
            )),
            events,
            keyboard: encoder_config(cfg!(target_os = "macos"), false),
            keymap,
            locale,
            config,
            theme: theme::default_theme(),
        },
        geometry,
    )
}

/// A directory tree answered from memory, with the requests it received.
struct MockSftp {
    inner: Arc<Mutex<MockState>>,
}

struct MockState {
    start: String,
    listings: HashMap<String, Result<Vec<SftpDirectoryEntry>, String>>,
    fail_next: Option<String>,
    requests: Vec<Option<String>>,
}

impl MockSftp {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(MockState {
                start: START_DIR.to_string(),
                listings: HashMap::new(),
                fail_next: None,
                requests: Vec::new(),
            })),
        }
    }

    fn with_dir(&self, path: &str, entries: Vec<SftpDirectoryEntry>) -> &Self {
        self.state().listings.insert(path.to_string(), Ok(entries));
        self
    }

    fn fail_next(&self, error: &str) -> &Self {
        self.state().fail_next = Some(error.to_string());
        self
    }

    fn fetch_count(&self) -> usize {
        self.state().requests.len()
    }

    fn requests(&self) -> Vec<Option<String>> {
        self.state().requests.clone()
    }

    fn loader(&self) -> SftpDirectoryLoader {
        let mock = Arc::clone(&self.inner);
        Arc::new(move |request: SftpListRequest| {
            let mock = Arc::clone(&mock);
            Box::pin(async move { answer(&mock, request.path) })
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn answer(
    mock: &Mutex<MockState>,
    requested: Option<String>,
) -> Result<SftpDirectoryListing, String> {
    let mut state = mock.lock().unwrap_or_else(PoisonError::into_inner);
    state.requests.push(requested.clone());
    if let Some(error) = state.fail_next.take() {
        return Err(error);
    }
    let path = requested.unwrap_or_else(|| state.start.clone());
    match state.listings.get(&path) {
        Some(Ok(entries)) => Ok(SftpDirectoryListing {
            current_path: path.clone(),
            parent_path: (path != "/").then(|| parent_remote_path(&path)),
            entries: entries.clone(),
        }),
        Some(Err(error)) => Err(error.clone()),
        None => Err(format!("No such directory: {path}")),
    }
}

fn folder(base: &str, name: &str) -> SftpDirectoryEntry {
    entry(base, name, true)
}

fn file(base: &str, name: &str, size: u64) -> SftpDirectoryEntry {
    let mut entry = entry(base, name, false);
    entry.size = Some(size);
    entry
}

fn entry(base: &str, name: &str, is_dir: bool) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_string(),
        path: join_remote_path(base, name),
        is_dir,
        is_symlink: false,
        size: is_dir.then_some(0),
        modified_at: Some(1_700_000_000_000),
        permissions: Some(if is_dir { "drwxr-xr-x" } else { "-rw-r--r--" }.to_string()),
        mode: None,
        owner: Some("user".to_string()),
        group: Some("staff".to_string()),
    }
}

struct Harness<'a> {
    _runtime: GpuiRuntime,
    _root: Entity<gpui_kit::base::Root>,
    workspace: Entity<Prototype>,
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

impl<'a> Harness<'a> {
    fn new(cx: &'a mut TestAppContext, mock: &MockSftp) -> Self {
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
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let workspace = cx.new(|cx| make_workspace(&runtime, events, cx));
            built = Some(workspace.clone());
            gpui_kit::base::Root::new(workspace, window, cx)
        });
        let workspace = built.expect("the workspace entity is built with the window");
        let drawer = visual.update(|_, cx| drawer_of(&workspace, cx));
        let controller = visual.update(|_, cx| drawer.read(cx).controller());
        controller.set_loader(mock.loader());
        Self {
            _runtime: runtime,
            _root: root,
            workspace,
            visual,
        }
    }

    fn update<R>(
        &mut self,
        f: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>) -> R,
    ) -> R {
        let workspace = self.workspace.clone();
        self.visual
            .update(|window, cx| workspace.update(cx, |workspace, cx| f(workspace, window, cx)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&Prototype, &App) -> R) -> R {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| f(workspace.read(cx), cx))
    }

    fn active_id(&mut self) -> usize {
        self.read(|workspace, _| workspace.tabs.active_id())
    }

    fn tab_id(&mut self, id: usize) -> String {
        self.read(|workspace, _| {
            workspace
                .tabs
                .get(id)
                .expect("the tab exists")
                .binding
                .as_ref()
                .expect("the tab has a live binding")
                .tab_id()
                .to_owned()
        })
    }

    fn binding(&mut self, id: usize) -> Rc<TabBinding> {
        self.read(|workspace, _| {
            Rc::clone(
                workspace
                    .tabs
                    .get(id)
                    .expect("the tab exists")
                    .binding
                    .as_ref()
                    .expect("the tab has a live binding"),
            )
        })
    }

    /// Marks a local tab as an SSH session without opening a connection.
    fn mark_ssh(&mut self, id: usize) {
        self.update(|workspace, _, _| {
            let binding = workspace
                .tabs
                .get(id)
                .expect("the tab exists")
                .binding
                .as_ref()
                .expect("the tab has a live binding");
            binding.set_test_sftp_connection(&ssh_options());
        });
    }

    fn add_tab(&mut self) -> usize {
        self.update(|workspace, window, cx| {
            let previous = workspace.visible_ids();
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.refresh_panes(previous, window, cx);
            id
        })
    }

    fn select_tab(&mut self, id: usize) {
        self.update(|workspace, window, cx| workspace.select_tab(id, window, cx));
        self.render();
    }

    fn close_tab(&mut self, id: usize) {
        self.update(|workspace, window, cx| workspace.close_tab(id, window, cx));
        self.render();
    }

    fn render(&mut self) {
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn click(&mut self, id: &str) -> bool {
        let Some(bounds) = self.bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    fn click_row(&mut self, tab_id: &str, name: &str) -> bool {
        let Some(index) = self.row_index(tab_id, name) else {
            return false;
        };
        self.click(&format!("sftp-row-{index}"))
    }

    fn row_index(&mut self, tab_id: &str, name: &str) -> Option<usize> {
        self.state(tab_id, |state| {
            state
                .visible_entries
                .iter()
                .position(|entry| entry.name == name)
        })
        .flatten()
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

    fn shown(&mut self, id: &str) -> bool {
        self.bounds(id).is_some()
    }

    /// `debug_bounds` takes a `'static` selector; the tests build row ids at
    /// run time, so the selector is leaked for this one lookup.
    fn bounds(&mut self, id: &str) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        self.render();
        self.visual.debug_bounds(selector)
    }

    fn drawer(&mut self) -> Entity<SftpDrawerView> {
        let workspace = self.workspace.clone();
        self.visual.update(|_, cx| drawer_of(&workspace, cx))
    }

    fn drawer_focused(&mut self) -> bool {
        let drawer = self.drawer();
        self.visual
            .update(|window, cx| drawer.read(cx).has_focus(window))
    }

    fn pane_focused(&mut self, id: usize) -> bool {
        let workspace = self.workspace.clone();
        self.visual.update(|window, cx| {
            let tab = workspace.read(cx).tabs.get(id).expect("the tab exists");
            tab.view.read(cx).focus_handle().is_focused(window)
        })
    }

    fn state<T>(&mut self, tab_id: &str, f: impl FnOnce(&SftpDrawerState) -> T) -> Option<T> {
        let drawer = self.drawer();
        let controller = self.visual.update(|_, cx| drawer.read(cx).controller());
        controller.with_state(tab_id, f)
    }

    fn names(&mut self, tab_id: &str) -> Vec<String> {
        self.state(tab_id, |state| {
            state
                .visible_entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect()
        })
        .unwrap_or_default()
    }

    fn current_path(&mut self, tab_id: &str) -> Option<String> {
        self.state(tab_id, |state| state.current_path.clone())
    }

    fn drawer_open(&mut self, tab_id: &str) -> bool {
        self.state(tab_id, |state| state.open).unwrap_or(false)
    }

    fn wait_until(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.visual.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Waits for the tab's newest request to finish.
    fn wait_loaded(&mut self, tab_id: &str) {
        let tab_id = tab_id.to_string();
        self.wait_until("a finished directory request", |harness| {
            harness
                .state(&tab_id, |state| !state.loading && state.history.index >= 0)
                .unwrap_or(false)
        });
        self.render();
    }

    /// Waits for the tab's newest request to fail.
    fn wait_failed(&mut self, tab_id: &str) {
        let tab_id = tab_id.to_string();
        self.wait_until("a failed directory request", |harness| {
            harness
                .state(&tab_id, |state| !state.loading && state.error.is_some())
                .unwrap_or(false)
        });
        self.render();
    }

    fn wait_path(&mut self, tab_id: &str, path: &str) {
        let tab_id = tab_id.to_string();
        let path = path.to_string();
        self.wait_until("a directory to open", |harness| {
            harness.current_path(&tab_id).as_deref() == Some(path.as_str())
        });
    }

    fn open_drawer(&mut self) -> String {
        let id = self.active_id();
        self.mark_ssh(id);
        // The SSH connection header owns the drawer's entry, so it has to be
        // laid out before the click can find it.
        self.render();
        assert!(
            self.click(SFTP_BUTTON_ID),
            "the SSH header's SFTP toggle is laid out"
        );
        let tab_id = self.tab_id(id);
        self.wait_loaded(&tab_id);
        tab_id
    }
}

fn drawer_of(workspace: &Entity<Prototype>, cx: &App) -> Entity<SftpDrawerView> {
    workspace
        .read(cx)
        .ui
        .sftp_drawer
        .clone()
        .expect("the window always installs its drawer")
}

#[gpui_kit::test]
fn toggle_opens_the_ssh_drawer_and_closing_keeps_the_session(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            folder(START_DIR, "docs"),
            file(START_DIR, "notes.txt", 2048),
            file(START_DIR, ".env", 12),
        ],
    );
    let mut harness = Harness::new(cx, &mock);
    let pane_id = harness.active_id();
    let binding = harness.binding(pane_id);
    let visible = harness.read(|workspace, _| workspace.visible_ids());
    let sizes = harness.read(|workspace, _| workspace.splits.split_sizes(pane_id, &[]));

    // A local tab has no SSH header, so its drawer entry is not on screen and
    // the window chord opens nothing.
    assert!(!harness.shown("sftp-toggle-button"));
    assert!(!harness.shown(SFTP_BUTTON_ID));
    harness.press(toggle_chord());
    assert!(!harness.shown(DRAWER_ID));
    assert!(mock.requests().is_empty());

    harness.mark_ssh(pane_id);
    harness.render();
    assert!(harness.click(SFTP_BUTTON_ID));
    let tab_id = harness.tab_id(pane_id);
    harness.wait_loaded(&tab_id);
    assert_eq!(harness.current_path(&tab_id), Some(START_DIR.to_string()));
    assert_eq!(mock.requests(), vec![None]);
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.shown(LIST_ID));
    assert!(harness.drawer_focused());

    assert!(harness.click(CLOSE_ID));
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));

    // The window chord opens and closes the drawer, and closing through it
    // returns the keyboard to the pane as the button does.
    harness.press(toggle_chord());
    harness.wait_loaded(&tab_id);
    assert!(harness.shown(DRAWER_ID));
    harness.press(toggle_chord());
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));

    // The session, its card and its panes are exactly the ones from before.
    assert_eq!(harness.read(|workspace, _| workspace.tabs.len()), 1);
    assert!(Rc::ptr_eq(&binding, &harness.binding(pane_id)));
    assert_eq!(
        harness.read(|workspace, _| workspace.visible_ids()),
        visible
    );
    assert_eq!(
        harness.read(|workspace, _| workspace.splits.split_sizes(pane_id, &[])),
        sizes
    );
}

#[gpui_kit::test]
fn navigation_by_rows_buttons_crumbs_and_path_field(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![folder(START_DIR, "docs"), file(START_DIR, "notes.txt", 10)],
    );
    mock.with_dir("/home/user/docs", vec![file("/home/user/docs", "a.md", 5)]);
    mock.with_dir("/home", vec![folder("/home", "user")]);
    mock.with_dir("/", vec![folder("/", "home"), folder("/", "var")]);
    mock.with_dir("/var/log", vec![file("/var/log", "syslog", 100)]);
    let mut harness = Harness::new(cx, &mock);
    let tab_id = harness.open_drawer();

    // Select a folder row, then open it with Enter.
    assert!(harness.click_row(&tab_id, "docs"));
    assert_eq!(
        harness.state(&tab_id, |state| state.selected_path().map(str::to_owned)),
        Some(Some("/home/user/docs".to_string()))
    );
    harness.press("enter");
    harness.wait_path(&tab_id, "/home/user/docs");

    // The drawer's own chord goes back while it has focus; its buttons keep
    // working for the rest of the route.
    harness.press("alt-left");
    harness.wait_path(&tab_id, START_DIR);
    assert!(harness.click(FORWARD_ID));
    harness.wait_path(&tab_id, "/home/user/docs");
    assert!(harness.click(BACK_ID));
    harness.wait_path(&tab_id, START_DIR);
    assert!(harness.click(FORWARD_ID));
    harness.wait_path(&tab_id, "/home/user/docs");
    assert!(harness.click(FORWARD_ID));
    harness.wait_path(&tab_id, "/home/user/docs");
    assert!(harness.click(UP_ID));
    harness.wait_path(&tab_id, START_DIR);

    // The root breadcrumb is a direct navigation.
    assert!(harness.click(&breadcrumb_id(0)));
    harness.wait_path(&tab_id, "/");

    // Typing a path opens it, and Enter leaves the field.
    assert!(harness.click(PATH_EDIT_ID));
    assert!(harness.shown(PATH_INPUT_ID));
    harness.type_text("/var/log");
    harness.press("enter");
    harness.wait_path(&tab_id, "/var/log");
    assert!(!harness.shown(PATH_INPUT_ID));

    // Escape cancels the field without navigating or fetching anything.
    let before = mock.fetch_count();
    assert!(harness.click(PATH_EDIT_ID));
    assert!(harness.shown(PATH_INPUT_ID));
    harness.type_text("/nope");
    harness.press("escape");
    harness.render();
    assert!(!harness.shown(PATH_INPUT_ID));
    assert_eq!(harness.current_path(&tab_id), Some("/var/log".to_string()));
    assert_eq!(
        harness.state(&tab_id, |state| state.path_editing),
        Some(false)
    );
    assert_eq!(mock.fetch_count(), before);
    assert!(!harness.shown(ERROR_ID));

    // The path chord opens the same field the button does.
    harness.press(&format!("{}-l", modifier()));
    assert!(harness.shown(PATH_INPUT_ID));
    harness.press("escape");
    assert!(!harness.shown(PATH_INPUT_ID));
}

#[gpui_kit::test]
fn sorting_and_the_hidden_toggle_rearrange_without_fetching(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(
        START_DIR,
        vec![
            folder(START_DIR, "docs"),
            file(START_DIR, "notes.txt", 10),
            file(START_DIR, ".env", 5000),
        ],
    );
    let mut harness = Harness::new(cx, &mock);
    let tab_id = harness.open_drawer();
    // Folders stay ahead of files whatever the sort column is.
    assert_eq!(harness.names(&tab_id), ["docs", ".env", "notes.txt"]);
    let fetches = mock.fetch_count();

    assert!(harness.click("sftp-sort-size"));
    assert_eq!(harness.names(&tab_id), ["docs", "notes.txt", ".env"]);
    assert!(harness.click("sftp-sort-name"));
    assert_eq!(harness.names(&tab_id), ["docs", ".env", "notes.txt"]);

    // Hiding and restoring dotfiles never asks the server for the folder.
    assert!(harness.click(HIDDEN_ID));
    assert_eq!(harness.names(&tab_id), ["docs", "notes.txt"]);
    assert!(harness.click(HIDDEN_ID));
    assert_eq!(harness.names(&tab_id), ["docs", ".env", "notes.txt"]);
    assert_eq!(mock.fetch_count(), fetches);
}

#[gpui_kit::test]
fn a_failed_listing_offers_a_retry_that_recovers(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    mock.fail_next("the connection dropped");
    let mut harness = Harness::new(cx, &mock);
    let pane_id = harness.active_id();
    harness.mark_ssh(pane_id);
    harness.render();
    assert!(harness.click(SFTP_BUTTON_ID));
    let tab_id = harness.tab_id(pane_id);
    harness.wait_failed(&tab_id);
    assert_eq!(
        harness.state(&tab_id, |state| state.error.clone()),
        Some(Some("the connection dropped".to_string()))
    );
    assert!(harness.shown(ERROR_ID));
    assert!(harness.shown(RETRY_ID));

    assert!(harness.click(RETRY_ID));
    harness.wait_loaded(&tab_id);
    assert!(!harness.shown(ERROR_ID));
    assert_eq!(harness.names(&tab_id), ["a.txt"]);
    assert_eq!(mock.fetch_count(), 2);
}

#[gpui_kit::test]
fn ten_thousand_entries_lay_out_and_paint(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    let entries = (0..10_000)
        .map(|index| file(START_DIR, &format!("file-{index:05}.txt"), index as u64))
        .collect();
    mock.with_dir(START_DIR, entries);
    let mut harness = Harness::new(cx, &mock);
    let tab_id = harness.open_drawer();
    assert_eq!(
        harness.state(&tab_id, |state| state.visible_entries.len()),
        Some(10_000)
    );
    harness.render();
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.shown(LIST_ID));
    // The list only paints the visible window, so the last row has no bounds.
    assert!(harness.shown("sftp-row-0"));
    assert!(!harness.shown("sftp-row-9999"));
}

#[gpui_kit::test]
fn tabs_keep_their_own_drawer_and_closing_one_forgets_it(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    mock.with_dir("/var/log", vec![file("/var/log", "syslog", 2)]);
    let mut harness = Harness::new(cx, &mock);
    let first = harness.active_id();
    let first_tab = harness.open_drawer();

    let second = harness.add_tab();
    harness.mark_ssh(second);
    harness.select_tab(second);
    assert!(!harness.shown(DRAWER_ID));

    harness.render();
    assert!(harness.click(SFTP_BUTTON_ID));
    let second_tab = harness.tab_id(second);
    harness.wait_loaded(&second_tab);
    assert!(harness.click(PATH_EDIT_ID));
    harness.type_text("/var/log");
    harness.press("enter");
    harness.wait_path(&second_tab, "/var/log");

    // Each tab shows the directory its own drawer opened.
    harness.select_tab(first);
    assert!(harness.shown(DRAWER_ID));
    assert_eq!(
        harness.current_path(&first_tab),
        Some(START_DIR.to_string())
    );
    assert_eq!(
        harness.current_path(&second_tab),
        Some("/var/log".to_string())
    );
    harness.select_tab(second);
    assert!(harness.shown(DRAWER_ID));
    assert_eq!(
        harness.current_path(&second_tab),
        Some("/var/log".to_string())
    );

    // Closing the second tab removes its drawer state and releases its rows.
    harness.close_tab(second);
    assert!(!harness.drawer_open(&second_tab));
    assert!(!harness.state(&second_tab, |state| state.open).is_some());
    assert_eq!(
        harness.current_path(&first_tab),
        Some(START_DIR.to_string())
    );
    harness.select_tab(first);
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.drawer_open(&first_tab));
}

#[gpui_kit::test]
fn the_ssh_header_toggles_the_drawer_and_pins_and_unpins_itself(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock);
    let pane_id = harness.active_id();

    // A local tab has no SSH header at all.
    assert!(!harness.shown(HEADER_ID));

    harness.mark_ssh(pane_id);
    harness.render();
    assert!(harness.shown(HEADER_ID));
    assert!(harness.shown(SFTP_BUTTON_ID));
    assert!(!harness.shown(RESTORE_ID));

    assert!(harness.click(SFTP_BUTTON_ID));
    let tab_id = harness.tab_id(pane_id);
    harness.wait_loaded(&tab_id);
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.drawer_focused());

    // The same button closes the drawer and gives the keyboard back to the
    // terminal.
    assert!(harness.click(SFTP_BUTTON_ID));
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));

    // Unpinning leaves the floating chip, and the chip pins the strip again.
    assert!(harness.click(UNPIN_ID));
    assert!(!harness.shown(HEADER_ID));
    assert!(harness.shown(RESTORE_ID));
    assert_eq!(pinned(&mut harness, pane_id), Some(false));
    assert!(harness.click(RESTORE_ID));
    assert!(harness.shown(HEADER_ID));
    assert!(!harness.shown(RESTORE_ID));
    assert_eq!(pinned(&mut harness, pane_id), Some(true));
}

#[gpui_kit::test]
fn the_open_drawer_covers_the_pane_below_the_terminal_strip(cx: &mut TestAppContext) {
    let mock = MockSftp::new();
    mock.with_dir(START_DIR, vec![file(START_DIR, "a.txt", 1)]);
    let mut harness = Harness::new(cx, &mock);
    let pane_id = harness.active_id();
    harness.mark_ssh(pane_id);
    let tab_id = harness.open_drawer();

    let pane = harness
        .bounds(&format!("workspace-pane-{pane_id}"))
        .expect("the pane is laid out");
    let surface = harness
        .bounds(&format!("workspace-pane-surface-{pane_id}"))
        .expect("the terminal surface is laid out");
    let backdrop = harness
        .bounds(PEEK_BACKDROP_ID)
        .expect("the peek strip is laid out");
    let overlay = harness
        .bounds(DRAWER_OVERLAY_ID)
        .expect("the drawer's box is laid out");
    let drawer = harness.bounds(DRAWER_ID).expect("the drawer is laid out");
    let close_to =
        |actual: gpui_kit::Pixels, expected: f32| (f32::from(actual) - expected).abs() <= 1.0;

    // The header takes 28px off the top of the pane; the drawer sits in the
    // terminal surface below it.
    assert!(close_to(pane.size.height - surface.size.height, 28.0));
    assert_eq!(surface.origin.y, pane.origin.y + gpui_kit::px(28.0));
    assert_eq!(surface.size.width, pane.size.width);

    // The peek strip is the top 5% of the surface, and the drawer covers
    // everything below it, at the pane's full width.
    assert_eq!(backdrop.origin, surface.origin);
    assert_eq!(backdrop.size.width, surface.size.width);
    assert!(close_to(
        backdrop.size.height,
        f32::from(surface.size.height) * 0.05
    ));
    assert_eq!(overlay.size.width, surface.size.width);
    assert!(close_to(
        overlay.origin.y,
        f32::from(surface.origin.y) + f32::from(surface.size.height) * 0.05
    ));
    assert!(close_to(
        overlay.size.height,
        f32::from(surface.size.height) * 0.95
    ));

    // The sheet fills its box: full width and full height, with no sidebar
    // width of its own.
    assert_eq!(drawer.origin, overlay.origin);
    assert_eq!(drawer.size, overlay.size);
    assert!(harness.drawer_open(&tab_id));

    // The strip of terminal above the drawer closes it and takes the keyboard.
    assert!(harness.click(PEEK_BACKDROP_ID));
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));

    // The strip's own background does the same, as the WebView's mouse-down
    // handler on the connection header does.
    assert!(harness.click(SFTP_BUTTON_ID));
    harness.wait_loaded(&tab_id);
    assert!(harness.shown(DRAWER_ID));
    assert!(harness.click(HEADER_ID));
    assert!(!harness.shown(DRAWER_ID));
    assert!(harness.pane_focused(pane_id));
}

/// The pin choice a tab's saved record holds, as the header writes it.
fn pinned(harness: &mut Harness<'_>, pane_id: usize) -> Option<bool> {
    let choice = harness.read(|workspace, _| {
        workspace
            .tabs
            .get(pane_id)
            .map(|tab| tab.saved.connection_header_pinned)
    });
    choice.flatten()
}
