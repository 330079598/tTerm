use super::{
    COLLAPSED_TABS_PINNED, COLLAPSED_TABS_RECENT, is_collapsed_tabs_category,
    normalize_cwd_for_sync,
};
use crate::sync::collapsed_tabs::paths::expand_cwd_from_sync;

#[test]
fn unix_home_paths_become_tilde_paths() {
    let home = Some("/Users/alice");
    assert_eq!(normalize_cwd_for_sync("/Users/alice", home), "~");
    assert_eq!(
        normalize_cwd_for_sync("/Users/alice/Code/tTerm", home),
        "~/Code/tTerm"
    );
    assert_eq!(normalize_cwd_for_sync("/Users/alice/", home), "~/");
    assert_eq!(
        normalize_cwd_for_sync("/Users/alice2/Code", home),
        "/Users/alice2/Code"
    );
    assert_eq!(
        normalize_cwd_for_sync("/Users/alice-other/Code", home),
        "/Users/alice-other/Code"
    );
    assert_eq!(normalize_cwd_for_sync("/opt/work", home), "/opt/work");
}

#[cfg(not(windows))]
#[test]
fn unix_backslashes_stay_part_of_the_file_name() {
    let home = Some("/Users/alice");
    assert_eq!(
        normalize_cwd_for_sync(r"/Users/alice/foo\bar", home),
        r"~/foo\bar"
    );
    assert_eq!(
        normalize_cwd_for_sync(r"/Users/alice\foo", home),
        r"/Users/alice\foo"
    );
    assert_eq!(
        expand_cwd_from_sync(r"~/foo\bar", home),
        r"/Users/alice/foo\bar"
    );
}

#[test]
fn windows_home_paths_become_tilde_paths() {
    let home = Some(r"C:\Users\alice");
    assert_eq!(normalize_cwd_for_sync(r"C:\Users\alice", home), "~");
    assert_eq!(
        normalize_cwd_for_sync(r"C:\Users\alice\Code\tTerm", home),
        "~/Code/tTerm"
    );
    assert_eq!(normalize_cwd_for_sync(r"D:\work", home), r"D:\work");
    assert_eq!(
        expand_cwd_from_sync("~/Code/tTerm", home),
        r"C:\Users\alice\Code\tTerm"
    );
}

#[test]
fn collapsed_categories_and_scope_match_their_names() {
    assert!(is_collapsed_tabs_category(COLLAPSED_TABS_PINNED));
    assert!(is_collapsed_tabs_category(COLLAPSED_TABS_RECENT));
    assert!(!is_collapsed_tabs_category("collapsedTabs"));
}
