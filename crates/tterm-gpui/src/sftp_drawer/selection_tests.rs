//! Behaviour tests for the drawer's multi-selection.

use tterm_core::sftp::entry::SftpDirectoryEntry;

use super::selection::SftpSelection;
use super::state::SftpDrawerState;
use super::test_support::{entry, listing};

/// A drawer showing `entries` from `/home/user`.
fn state_with(entries: Vec<SftpDirectoryEntry>) -> SftpDrawerState {
    let mut state = SftpDrawerState::default();
    let generation = state.begin_load(None);
    assert!(state.apply_listing(generation, listing("/home/user", Some("/home"), entries)));
    state
}

/// The drawer's rows: a folder, two files and a file inside the folder.
fn sample_state() -> SftpDrawerState {
    state_with(vec![
        entry("/home/user", "sub", true),
        entry("/home/user", "keep.txt", false),
        entry("/home/user", ".env", false),
        entry("/home/user/sub", "child.txt", false),
    ])
}

fn paths(entries: &[&SftpDirectoryEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.path.clone()).collect()
}

fn visible_paths(state: &SftpDrawerState) -> Vec<String> {
    state
        .visible_entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect()
}

#[test]
fn a_plain_click_moves_the_focus_without_selecting() {
    let mut selection = SftpSelection::new();
    selection.toggle("/a");
    selection.toggle("/b");
    assert_eq!(selection.len(), 2);

    selection.click("/c");
    assert!(
        selection.selected_paths.is_empty(),
        "outside selection mode a plain click only moves the focus"
    );
    assert_eq!(selection.active_path.as_deref(), Some("/c"));
    assert_eq!(selection.anchor_path.as_deref(), Some("/c"));
}

#[test]
fn a_plain_click_on_a_row_keeps_the_header_quiet() {
    let mut state = sample_state();
    state.click_row("/home/user/keep.txt");

    assert!(state.selection.is_empty(), "the header shows no count");
    assert_eq!(state.selected_path(), Some("/home/user/keep.txt"));
    assert!(state.selection_entries().is_empty());
    assert_eq!(
        state
            .target_entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<Vec<_>>(),
        vec!["/home/user/keep.txt".to_owned()],
        "Delete, F2 and the context menu still act on the focused row"
    );
}

#[test]
fn the_first_modifier_click_promotes_the_focused_row() {
    let mut state = sample_state();
    state.click_row("/home/user/sub");
    state.toggle_row("/home/user/keep.txt");

    assert_eq!(
        state.selection.selected_paths,
        [
            "/home/user/sub".to_owned(),
            "/home/user/keep.txt".to_owned()
        ],
        "the row highlighted before the modifier click joins the selection"
    );
    assert!(state.selection_mode);

    state.toggle_row("/home/user/.env");
    assert_eq!(
        state.selection.selected_paths.len(),
        3,
        "later modifier clicks toggle without promoting anything again"
    );
}

#[test]
fn a_pointer_range_keeps_its_explicit_anchor() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;

    selection.select_range_from(rows, &rows[0].path, &rows[2].path);
    assert_eq!(
        selection.selected_paths,
        vec![
            rows[0].path.clone(),
            rows[1].path.clone(),
            rows[2].path.clone(),
        ]
    );
    assert_eq!(
        selection.anchor_path.as_deref(),
        Some(rows[0].path.as_str())
    );
    assert_eq!(
        selection.active_path.as_deref(),
        Some(rows[2].path.as_str())
    );
}

#[test]
fn toggling_adds_and_removes_rows_and_moves_the_anchor() {
    let mut selection = SftpSelection::new();
    selection.toggle("/a");

    selection.toggle("/b");
    assert_eq!(selection.selected_paths, ["/a".to_owned(), "/b".to_owned()]);
    assert_eq!(selection.active_path.as_deref(), Some("/b"));
    assert_eq!(selection.anchor_path.as_deref(), Some("/b"));

    selection.toggle("/b");
    assert_eq!(
        selection.selected_paths,
        ["/a".to_owned()],
        "toggling a selected row removes it"
    );
    assert_eq!(selection.active_path.as_deref(), Some("/b"));
    assert!(!selection.contains("/b"));
    assert!(selection.contains("/a"));

    selection.toggle("/a");
    assert!(selection.is_empty());
}

#[test]
fn a_shift_click_selects_the_range_forward_and_backward() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;
    let first = rows[0].path.clone();
    let third = rows[2].path.clone();

    selection.click(&first);
    selection.select_range(rows, &third);
    assert_eq!(
        selection.selected_paths,
        vec![
            rows[0].path.clone(),
            rows[1].path.clone(),
            rows[2].path.clone(),
        ],
        "the range runs from the anchor to the clicked row"
    );
    assert_eq!(selection.active_path.as_deref(), Some(third.as_str()));
    assert_eq!(
        selection.anchor_path.as_deref(),
        Some(first.as_str()),
        "the anchor stays where the range started"
    );

    // Backwards from a lower anchor: the range runs up to the row clicked.
    let fourth = rows[3].path.clone();
    selection.click(&fourth);
    selection.select_range(rows, &first);
    assert_eq!(
        selection.selected_paths,
        vec![
            rows[0].path.clone(),
            rows[1].path.clone(),
            rows[2].path.clone(),
            rows[3].path.clone(),
        ]
    );
    assert_eq!(selection.active_path.as_deref(), Some(first.as_str()));
    assert_eq!(selection.anchor_path.as_deref(), Some(fourth.as_str()));

    // Without an anchor the click selects one row, as a plain click does.
    let mut fresh = SftpSelection::new();
    fresh.select_range(rows, &third);
    assert_eq!(fresh.selected_paths, std::slice::from_ref(&third));
    assert_eq!(fresh.anchor_path.as_deref(), Some(third.as_str()));
}

#[test]
fn a_range_to_a_path_the_listing_dropped_selects_only_that_path() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    selection.click(&state.visible_entries[0].path);

    selection.select_range(&state.visible_entries, "/home/user/missing");
    assert_eq!(selection.selected_paths, ["/home/user/missing".to_owned()]);
}

#[test]
fn selecting_all_keeps_a_visible_focus_and_moves_an_invisible_one() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;

    selection.click(&rows[1].path);
    selection.select_all(rows);
    assert_eq!(selection.len(), rows.len());
    assert_eq!(
        selection.active_path.as_deref(),
        Some(rows[1].path.as_str()),
        "the focus stays on the row it was on"
    );
    assert_eq!(selection.anchor_path, selection.active_path);

    let mut fresh = SftpSelection::new();
    fresh.select_all(rows);
    assert_eq!(fresh.active_path.as_deref(), Some(rows[0].path.as_str()));
}

#[test]
fn hiding_a_dotfile_prunes_it_and_clears_its_focus() {
    let mut state = sample_state();
    let dotfile = "/home/user/.env".to_owned();
    state.selection.toggle(&dotfile);
    state.selection.toggle("/home/user/keep.txt");
    assert_eq!(state.selection.len(), 2);

    state.toggle_show_hidden();
    assert!(
        !state.visible_entries.iter().any(|row| row.path == dotfile),
        "the dotfile is hidden"
    );
    assert!(!state.selection.contains(&dotfile));
    assert!(state.selection.contains("/home/user/keep.txt"));
    assert_eq!(
        state.selection.active_path.as_deref(),
        Some("/home/user/keep.txt"),
        "the focus stays on the selected row that is still visible"
    );

    state.toggle_show_hidden();
    assert!(
        !state.selection.contains(&dotfile),
        "a row that comes back from hiding does not come back selected"
    );

    state.selection.click(&dotfile);
    state.toggle_show_hidden();
    assert_eq!(
        state.selection.active_path, None,
        "hiding the focused row clears the focus"
    );
    assert_eq!(state.selection.anchor_path, None);
}

#[test]
fn a_context_menu_on_a_selected_row_acts_on_the_whole_selection() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;
    selection.toggle(&rows[0].path);
    selection.toggle(&rows[1].path);

    let targets = selection.target_entries(rows, Some(&rows[0].path));
    assert_eq!(
        paths(&targets),
        vec![rows[0].path.clone(), rows[1].path.clone()],
        "the selection order is kept"
    );
    assert_eq!(selection.context_selection_count(Some(&rows[1].path)), 2);
}

#[test]
fn a_context_menu_on_another_row_acts_on_that_row_alone() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;
    selection.click(&rows[0].path);

    let targets = selection.target_entries(rows, Some(&rows[2].path));
    assert_eq!(paths(&targets), vec![rows[2].path.clone()]);
    assert_eq!(
        selection.context_selection_count(Some(&rows[2].path)),
        1,
        "a row outside the selection counts alone"
    );
}

#[test]
fn without_a_context_menu_the_focused_row_is_the_target() {
    let state = sample_state();
    let mut selection = SftpSelection::new();
    let rows = &state.visible_entries;

    assert!(selection.target_entries(rows, None).is_empty());
    assert_eq!(selection.context_selection_count(None), 0);

    selection.click(&rows[1].path);
    let targets = selection.target_entries(rows, None);
    assert_eq!(paths(&targets), vec![rows[1].path.clone()]);

    selection.clear();
    assert!(selection.target_entries(rows, None).is_empty());
}

#[test]
fn deleting_a_folder_drops_its_nested_children_from_the_listing() {
    let mut state = sample_state();
    let nested = "/home/user/sub/child.txt".to_owned();
    state.select_all();
    assert!(state.selection.contains(&nested));

    state.optimistically_remove_deleted(&["/home/user/sub".to_owned()]);

    let remaining = visible_paths(&state);
    assert!(
        !remaining
            .iter()
            .any(|path| path.starts_with("/home/user/sub")),
        "the folder and everything beneath it is gone"
    );
    assert!(remaining.contains(&"/home/user/keep.txt".to_owned()));
    assert!(!state.selection.contains("/home/user/sub"));
    assert!(!state.selection.contains(&nested));
    assert!(state.selection.contains("/home/user/keep.txt"));
}

#[test]
fn a_refresh_keeps_the_selection_and_navigating_clears_it() {
    let mut state = sample_state();
    state.selection.toggle("/home/user/keep.txt");
    state.selection.toggle("/home/user/.env");

    // A refresh answers with the same directory; the rows it dropped go.
    let generation = state.begin_load(None);
    assert!(state.apply_listing(
        generation,
        listing(
            "/home/user",
            Some("/home"),
            vec![entry("/home/user", "keep.txt", false)]
        )
    ));
    assert_eq!(
        state.selection.selected_paths,
        ["/home/user/keep.txt".to_owned()]
    );

    let generation = state.begin_load(None);
    assert!(state.apply_listing(
        generation,
        listing(
            "/var/log",
            Some("/var"),
            vec![entry("/var/log", "syslog", false)]
        )
    ));
    assert!(
        state.selection.is_empty(),
        "another directory starts unselected"
    );
    assert_eq!(state.selected_path(), None);
}
