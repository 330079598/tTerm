//! Behaviour tests for the SFTP drawer's state, controller and loader.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};
use tterm_core::sftp::view::sort::{
    DEFAULT_SFTP_VIEW_PREFERENCES, SftpSort, SftpSortColumn, SftpSortDirection,
};

use super::controller::{SftpDrawerController, SftpWake};
use super::loader::{SftpDirectoryLoader, SftpListRequest};
use super::state::{
    DEFAULT_SFTP_DRAWER_WIDTH, MAX_SFTP_DRAWER_WIDTH, MIN_SFTP_DRAWER_WIDTH, SftpDrawerState,
};

const WAIT: Duration = Duration::from_secs(5);

fn entry(parent: &str, name: &str, is_dir: bool) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        name: name.to_owned(),
        path: join_remote_path(parent, name),
        is_dir,
        is_symlink: false,
        size: None,
        modified_at: None,
        permissions: None,
        mode: None,
        owner: None,
        group: None,
    }
}

fn sized(entry: SftpDirectoryEntry, size: u64, modified_at: i64) -> SftpDirectoryEntry {
    SftpDirectoryEntry {
        size: Some(size),
        modified_at: Some(modified_at),
        ..entry
    }
}

fn listing(
    path: &str,
    parent: Option<&str>,
    entries: Vec<SftpDirectoryEntry>,
) -> SftpDirectoryListing {
    SftpDirectoryListing {
        current_path: path.to_owned(),
        parent_path: parent.map(str::to_owned),
        entries,
    }
}

fn sample_listing() -> SftpDirectoryListing {
    let parent = "/home/user";
    listing(
        parent,
        Some("/home"),
        vec![
            sized(entry(parent, "zeta.txt", false), 300, 3),
            entry(parent, "docs", true),
            entry(parent, "alpha.log", false),
            sized(entry(parent, "archive", true), 0, 9),
            entry(parent, ".env", false),
        ],
    )
}

fn loaded_state() -> SftpDrawerState {
    let mut state = SftpDrawerState::default();
    let generation = state.begin_load(None);
    assert!(state.apply_listing(generation, sample_listing()));
    state
}

fn load_listing(state: &mut SftpDrawerState, path: &str, history_target: Option<i32>) {
    let generation = state.begin_load(history_target);
    let entries = vec![entry(path, "keep.txt", false)];
    assert!(
        state.apply_listing(generation, listing(path, Some("/parent"), entries)),
        "the newest generation applies"
    );
}

#[test]
fn the_initial_listing_records_history_and_sorts_folders_first() {
    let mut state = SftpDrawerState::new(DEFAULT_SFTP_VIEW_PREFERENCES);
    let generation = state.begin_load(None);
    assert!(state.loading);
    assert!(state.error.is_none());

    assert!(state.apply_listing(generation, sample_listing()));
    assert!(!state.loading);
    assert_eq!(state.current_path, "/home/user");
    assert_eq!(state.parent_path.as_deref(), Some("/home"));
    assert_eq!(state.history.paths, vec!["/home/user".to_owned()]);
    assert_eq!(state.history.index, 0);

    let names: Vec<&str> = state
        .visible_entries
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["archive", "docs", ".env", "alpha.log", "zeta.txt"],
        "folders come first, then names in ascending order"
    );
    assert_eq!(state.raw_entries.len(), 5);

    assert!(!state.can_go_back());
    assert!(!state.can_go_forward());
    assert!(state.can_go_up());

    let breadcrumbs: Vec<String> = state
        .breadcrumbs()
        .iter()
        .map(|crumb| crumb.label.clone())
        .collect();
    assert_eq!(breadcrumbs, ["/", "home", "user"]);
    assert_eq!(
        state.breadcrumbs().last().map(|crumb| crumb.path.clone()),
        Some("/home/user".to_owned())
    );
}

#[test]
fn back_and_forward_follow_the_history_and_an_ordinary_visit_drops_the_forward_entries() {
    let mut state = SftpDrawerState::default();
    load_listing(&mut state, "/home/user", None);
    load_listing(&mut state, "/home/user/docs", None);
    load_listing(&mut state, "/var/log", None);
    assert_eq!(state.history.index, 2);

    let (index, path) = state.back_target().expect("a directory to go back to");
    assert_eq!((index, path.as_str()), (1, "/home/user/docs"));
    load_listing(&mut state, &path, Some(index));
    assert_eq!(state.current_path, "/home/user/docs");

    let (index, path) = state.back_target().expect("a directory to go back to");
    assert_eq!((index, path.as_str()), (0, "/home/user"));
    load_listing(&mut state, &path, Some(index));
    assert_eq!(state.current_path, "/home/user");

    let (index, path) = state
        .forward_target()
        .expect("a directory to go forward to");
    assert_eq!((index, path.as_str()), (1, "/home/user/docs"));
    load_listing(&mut state, &path, Some(index));
    assert_eq!(state.current_path, "/home/user/docs");
    assert_eq!(state.history.index, 1);

    load_listing(&mut state, "/etc", None);
    assert_eq!(
        state.history.paths,
        vec![
            "/home/user".to_owned(),
            "/home/user/docs".to_owned(),
            "/etc".to_owned(),
        ],
        "opening a new directory truncates the entries ahead"
    );
    assert_eq!(state.history.index, 2);
    assert!(state.forward_target().is_none());
}

#[test]
fn a_failed_back_step_drops_the_dead_entry_and_keeps_the_directory_on_screen() {
    let mut state = SftpDrawerState::default();
    load_listing(&mut state, "/a", None);
    load_listing(&mut state, "/b", None);
    load_listing(&mut state, "/c", None);

    let (index, path) = state.back_target().expect("a directory to go back to");
    assert_eq!((index, path.as_str()), (1, "/b"));
    let generation = state.begin_load(Some(index));
    assert!(state.apply_error(generation, "Permission denied".to_owned()));

    assert!(!state.loading);
    assert_eq!(state.error.as_deref(), Some("Permission denied"));
    assert_eq!(state.current_path, "/c", "the failed target is not opened");
    assert_eq!(
        state.history.paths,
        vec!["/a".to_owned(), "/c".to_owned()],
        "the entry that could not load is gone"
    );
    assert_eq!(state.history.index, 1);
    assert_eq!(
        state.back_target(),
        Some((0, "/a".to_owned())),
        "the next step skips the dropped directory"
    );
}

#[test]
fn a_stale_listing_or_error_never_overwrites_the_newer_request() {
    let mut state = SftpDrawerState::default();
    let stale = state.begin_load(None);
    let current = state.begin_load(None);

    assert!(!state.apply_listing(stale, listing("/old", None, Vec::new())));
    assert_eq!(state.current_path, "/", "nothing was shown yet");
    assert!(state.loading, "the newer request is still in flight");

    assert!(!state.apply_error(stale, "late failure".to_owned()));
    assert!(state.error.is_none(), "the stale failure is discarded");

    assert!(state.apply_listing(current, listing("/new", None, Vec::new())));
    assert_eq!(state.current_path, "/new");
    assert!(!state.loading);

    assert!(
        !state.apply_listing(stale, listing("/older", None, Vec::new())),
        "a late answer cannot replace a shown directory"
    );
    assert_eq!(state.current_path, "/new");

    let stale_error = state.begin_load(None);
    let newer_error = state.begin_load(None);
    assert!(!state.apply_error(stale_error, "stale".to_owned()));
    assert!(state.error.is_none());
    assert!(state.apply_error(newer_error, "current".to_owned()));
    assert_eq!(state.error.as_deref(), Some("current"));
}

#[test]
fn sorting_flips_on_the_same_column_and_starts_ascending_on_another() {
    let mut state = loaded_state();
    assert_eq!(
        state.preferences.sort,
        SftpSort {
            column: SftpSortColumn::Name,
            direction: SftpSortDirection::Asc,
        }
    );

    state.toggle_sort(SftpSortColumn::Name);
    assert_eq!(state.preferences.sort.direction, SftpSortDirection::Desc);
    let names: Vec<&str> = state
        .visible_entries
        .iter()
        .map(|row| row.name.as_str())
        .collect();
    assert_eq!(names, ["docs", "archive", "zeta.txt", "alpha.log", ".env"]);

    state.toggle_sort(SftpSortColumn::Name);
    assert_eq!(state.preferences.sort.direction, SftpSortDirection::Asc);

    for column in [
        SftpSortColumn::Modified,
        SftpSortColumn::Size,
        SftpSortColumn::Kind,
        SftpSortColumn::Permissions,
        SftpSortColumn::Owner,
    ] {
        state.toggle_sort(column);
        assert_eq!(
            state.preferences.sort,
            SftpSort {
                column,
                direction: SftpSortDirection::Asc,
            },
            "a new column starts ascending"
        );
        assert_eq!(state.visible_entries.len(), 5, "sorting does not drop rows");
        state.toggle_sort(column);
        assert_eq!(
            state.preferences.sort,
            SftpSort {
                column,
                direction: SftpSortDirection::Desc,
            },
            "the same column flips"
        );
    }
}

#[test]
fn hiding_dotfiles_filters_and_restores_them_without_fetching_again() {
    let mut state = loaded_state();
    let raw_entries = state.raw_entries.len();

    state.toggle_show_hidden();
    assert!(!state.preferences.show_hidden);
    assert!(
        !state
            .visible_entries
            .iter()
            .any(|row| row.name.starts_with('.')),
        "dotfiles are hidden"
    );
    assert_eq!(
        state.raw_entries.len(),
        raw_entries,
        "the listing itself is kept"
    );

    state.toggle_show_hidden();
    assert!(state.preferences.show_hidden);
    assert!(
        state.visible_entries.iter().any(|row| row.name == ".env"),
        "dotfiles return at once"
    );
    assert_eq!(state.raw_entries.len(), raw_entries);
}

#[test]
fn the_width_is_clamped_and_keyboard_selection_stays_inside_the_table() {
    let mut state = SftpDrawerState::default();
    assert_eq!(state.width, DEFAULT_SFTP_DRAWER_WIDTH);

    state.set_width(100.0);
    assert_eq!(state.width, MIN_SFTP_DRAWER_WIDTH);
    state.set_width(5000.0);
    assert_eq!(state.width, MAX_SFTP_DRAWER_WIDTH);
    state.set_width(500.0);
    assert_eq!(state.width, 500.0);
    state.set_width(f32::NAN);
    assert_eq!(state.width, 500.0, "a non-finite width is ignored");

    state.move_selection(1);
    assert!(
        state.selected_path().is_none(),
        "an empty table selects nothing"
    );

    let mut state = loaded_state();
    let rows: Vec<String> = state
        .visible_entries
        .iter()
        .map(|row| row.path.clone())
        .collect();
    state.move_selection(1);
    assert_eq!(state.selected_path(), Some(rows[0].as_str()));
    state.move_selection(1);
    assert_eq!(state.selected_path(), Some(rows[1].as_str()));
    state.move_selection(-1);
    assert_eq!(state.selected_path(), Some(rows[0].as_str()));
    state.move_selection(-1);
    assert_eq!(
        state.selected_path(),
        Some(rows[0].as_str()),
        "clamped at the top"
    );
    state.move_selection(100);
    assert_eq!(
        state.selected_path(),
        Some(rows.last().expect("at least one row").as_str()),
        "clamped at the bottom"
    );

    state.select(None);
    state.move_selection(-1);
    assert_eq!(
        state.selected_path(),
        Some(rows.last().expect("at least one row").as_str()),
        "a backward step without a selection starts at the last row"
    );

    state.select(Some(rows[2].clone()));
    assert_eq!(
        state.selected_entry().map(|row| row.path.clone()),
        Some(rows[2].clone())
    );
    state.select(Some("/home/user/missing".to_owned()));
    assert!(state.selected_path().is_none());
    assert!(state.selected_entry().is_none());
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a test runtime")
}

fn ssh_connection() -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("ssh".to_owned()),
        host: Some("db.example".to_owned()),
        port: Some(22),
        username: Some("root".to_owned()),
        ..PtyConnectionOptions::default()
    }
}

fn mock_loader(calls: Arc<AtomicUsize>) -> SftpDirectoryLoader {
    Arc::new(move |request: SftpListRequest| {
        calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let path = request.path.unwrap_or_else(|| "/home/user".to_owned());
            let parent = parent_remote_path(&path);
            Ok(listing(
                &path,
                Some(&parent),
                vec![
                    entry(&path, "sub", true),
                    entry(&path, "keep.txt", false),
                    entry(&path, ".env", false),
                ],
            ))
        })
    })
}

fn wake_channel() -> (SftpWake, Receiver<()>) {
    let (sender, receiver) = mpsc::channel();
    let wake: SftpWake = Arc::new(move || {
        let _ = sender.send(());
    });
    (wake, receiver)
}

fn current_path(controller: &SftpDrawerController, tab_id: &str) -> String {
    controller
        .with_state(tab_id, |state| state.current_path.clone())
        .expect("the tab's drawer exists")
}

fn wait_until_loaded(controller: &SftpDrawerController, tab_id: &str, wake: &Receiver<()>) {
    let deadline = Instant::now() + WAIT;
    loop {
        let idle = controller
            .with_state(tab_id, |state| !state.loading && state.history.index >= 0)
            .unwrap_or(false);
        if idle {
            return;
        }
        if Instant::now() >= deadline {
            panic!("the directory request did not finish");
        }
        let _ = wake.recv_timeout(Duration::from_millis(20));
    }
}

#[test]
fn the_controller_navigates_and_keeps_its_state_when_the_drawer_closes_and_reopens() {
    let runtime = runtime();
    let calls = Arc::new(AtomicUsize::new(0));
    let (wake, notifications) = wake_channel();
    let controller = SftpDrawerController::with_loader(
        mock_loader(Arc::clone(&calls)),
        runtime.handle().clone(),
        wake,
    );
    let tab_id = "gpui-1";
    let connection = ssh_connection();

    assert!(
        controller.toggle(tab_id, connection.clone()),
        "the drawer opens"
    );
    assert!(controller.is_open(tab_id));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(current_path(&controller, tab_id), "/home/user");

    controller.navigate(
        tab_id,
        connection.clone(),
        Some("/home/user/docs".to_owned()),
    );
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(current_path(&controller, tab_id), "/home/user/docs");

    assert!(controller.go_back(tab_id, connection.clone()));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(current_path(&controller, tab_id), "/home/user");

    assert!(controller.go_forward(tab_id, connection.clone()));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(current_path(&controller, tab_id), "/home/user/docs");

    assert!(controller.refresh(tab_id, connection.clone()));
    wait_until_loaded(&controller, tab_id, &notifications);
    let history = controller
        .with_state(tab_id, |state| state.history.clone())
        .expect("the tab's drawer exists");
    assert_eq!(
        history.paths,
        vec!["/home/user".to_owned(), "/home/user/docs".to_owned()],
        "a refresh keeps the history as it was"
    );
    assert_eq!(history.index, 1);

    assert!(
        !controller.toggle(tab_id, connection.clone()),
        "the drawer closes"
    );
    let calls_before = calls.load(Ordering::SeqCst);
    assert_eq!(current_path(&controller, tab_id), "/home/user/docs");
    assert!(controller.toggle(tab_id, connection));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        calls_before,
        "reopening shows the kept directory without a round trip"
    );
    assert_eq!(current_path(&controller, tab_id), "/home/user/docs");
}

#[test]
fn removing_a_tab_forgets_its_drawer_and_the_next_open_starts_fresh() {
    let runtime = runtime();
    let calls = Arc::new(AtomicUsize::new(0));
    let (wake, notifications) = wake_channel();
    let controller = SftpDrawerController::with_loader(
        mock_loader(Arc::clone(&calls)),
        runtime.handle().clone(),
        wake,
    );
    let tab_id = "gpui-2";
    let connection = ssh_connection();

    assert!(controller.toggle(tab_id, connection.clone()));
    wait_until_loaded(&controller, tab_id, &notifications);
    controller.navigate(tab_id, connection.clone(), Some("/etc".to_owned()));
    wait_until_loaded(&controller, tab_id, &notifications);

    controller.remove_tab(tab_id);
    assert!(
        controller
            .with_state(tab_id, |state| state.current_path.clone())
            .is_none()
    );
    assert!(!controller.is_open(tab_id));

    let calls_before = calls.load(Ordering::SeqCst);
    assert!(controller.toggle(tab_id, connection));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        calls_before + 1,
        "a reused tab id starts its drawer over"
    );
    assert_eq!(current_path(&controller, tab_id), "/home/user");
}

#[test]
fn a_sort_or_hidden_choice_carries_over_to_the_next_drawer() {
    let runtime = runtime();
    let calls = Arc::new(AtomicUsize::new(0));
    let (wake, notifications) = wake_channel();
    let controller = SftpDrawerController::with_loader(
        mock_loader(Arc::clone(&calls)),
        runtime.handle().clone(),
        wake,
    );

    assert!(controller.toggle("first", ssh_connection()));
    wait_until_loaded(&controller, "first", &notifications);
    controller.toggle_sort("first", SftpSortColumn::Size);
    controller.toggle_show_hidden("first");
    assert_eq!(controller.preferences().sort.column, SftpSortColumn::Size);
    assert!(!controller.preferences().show_hidden);

    assert!(controller.toggle("second", ssh_connection()));
    let preferences = controller
        .with_state("second", |state| state.preferences)
        .expect("the second drawer exists");
    assert_eq!(preferences.sort.column, SftpSortColumn::Size);
    assert!(!preferences.show_hidden);
}

#[test]
fn open_at_path_opens_a_file_parent_and_selects_the_file() {
    let runtime = runtime();
    let (wake, notifications) = wake_channel();
    let loader: SftpDirectoryLoader = Arc::new(|request| {
        let requested = request.path.unwrap_or_default();
        Box::pin(async move {
            if requested == "/home/user/notes.txt" {
                return Err("Not a directory".to_string());
            }
            Ok(listing(
                "/home/user",
                Some("/home"),
                vec![
                    entry("/home/user", "docs", true),
                    entry("/home/user", "notes.txt", false),
                ],
            ))
        })
    });
    let controller = SftpDrawerController::with_loader(loader, runtime.handle().clone(), wake);
    let tab_id = "gpui-open-path";
    assert!(controller.open_at_path(tab_id, ssh_connection(), "/home/user/notes.txt"));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(current_path(&controller, tab_id), "/home/user");
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.selected_path().map(str::to_string))
            .flatten()
            .as_deref(),
        Some("/home/user/notes.txt")
    );
}

#[test]
fn open_at_path_opens_a_directory_directly() {
    let runtime = runtime();
    let (wake, notifications) = wake_channel();
    let loader: SftpDirectoryLoader = Arc::new(|request| {
        let requested = request.path.unwrap_or_else(|| "/".to_string());
        Box::pin(async move {
            Ok(listing(
                &requested,
                Some("/home"),
                vec![entry(&requested, "docs", true)],
            ))
        })
    });
    let controller = SftpDrawerController::with_loader(loader, runtime.handle().clone(), wake);
    let tab_id = "gpui-open-dir";
    assert!(controller.open_at_path(tab_id, ssh_connection(), "/home/user/docs"));
    wait_until_loaded(&controller, tab_id, &notifications);
    assert_eq!(current_path(&controller, tab_id), "/home/user/docs");
    assert_eq!(
        controller
            .with_state(tab_id, |state| state.selected_path().map(str::to_string))
            .flatten(),
        None
    );
}
