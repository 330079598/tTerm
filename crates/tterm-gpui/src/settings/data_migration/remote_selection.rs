//! Selection rules for the WebDAV remote-backup list.
//!
//! A refresh or a partial delete changes which files still exist. These
//! helpers keep the checked set limited to those files so a later action can
//! never send a name the server no longer has.

use std::collections::HashSet;

use tterm_core::backup::remote::RemoteBackupEntry;
use tterm_core::backup::remote::WebDavDeleteResult;

/// Adds or removes one file, returning whether it is checked afterwards.
pub(crate) fn toggle(selected: &mut HashSet<String>, file_name: &str, checked: bool) -> bool {
    if checked {
        selected.insert(file_name.to_string());
    } else {
        selected.remove(file_name);
    }
    checked
}

/// Replaces the checked set with every listed file, or with none.
pub(crate) fn set_all(
    selected: &mut HashSet<String>,
    file_names: impl IntoIterator<Item = String>,
    checked: bool,
) {
    selected.clear();
    if checked {
        selected.extend(file_names);
    }
}

/// Drops checked files that a fresh listing no longer contains.
pub(crate) fn retain_available<'a>(
    selected: &mut HashSet<String>,
    file_names: impl IntoIterator<Item = &'a str>,
) {
    let available: HashSet<&str> = file_names.into_iter().collect();
    selected.retain(|name| available.contains(name.as_str()));
}

/// Whether every listed file is checked; an empty list is never all selected.
///
/// The names are compared one by one, so a checked set that happens to have
/// the same size as the list but contains other names is not all selected.
pub(crate) fn all_selected<'a>(
    selected: &HashSet<String>,
    file_names: impl IntoIterator<Item = &'a str>,
) -> bool {
    let mut listed = 0_usize;
    for file_name in file_names {
        if !selected.contains(file_name) {
            return false;
        }
        listed += 1;
    }
    listed > 0
}

/// Forgets the files a delete actually removed.
pub(crate) fn remove_deleted(selected: &mut HashSet<String>, deleted: &[String]) {
    let deleted: HashSet<&str> = deleted.iter().map(String::as_str).collect();
    selected.retain(|name| !deleted.contains(name.as_str()));
}

/// Applies a server delete result to the visible list and its selection.
///
/// Only names in `deleted` leave the list; a file that failed stays visible
/// and checked so the user can retry it. The first failure is returned for
/// the caller to show.
pub(crate) fn apply_delete_result(
    entries: &mut Vec<RemoteBackupEntry>,
    selected: &mut HashSet<String>,
    result: WebDavDeleteResult,
) -> Option<String> {
    let deleted: HashSet<&str> = result.deleted.iter().map(String::as_str).collect();
    entries.retain(|entry| !deleted.contains(entry.file_name.as_str()));
    remove_deleted(selected, &result.deleted);
    result.error
}
