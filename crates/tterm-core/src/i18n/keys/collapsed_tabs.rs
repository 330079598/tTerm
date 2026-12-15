//! Catalogue keys for the collapsed tabs panel: the sets of tabs put away,
//! restoring them one tab or all at once, and deleting them.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    TITLE => "collapsedTabs.title",
    COLLAPSE_ALL => "collapsedTabs.collapseAll",
    RESTORE_ALL => "collapsedTabs.restoreAll",
    RESTORE_TAB => "collapsedTabs.restoreTab",
    DELETE_TAB => "collapsedTabs.deleteTab",
    DELETE_SET => "collapsedTabs.deleteSet",
    // The count is a plural form; the catalogue resolves it from this base.
    SET_TITLE => "collapsedTabs.setTitle",
    EMPTY => "collapsedTabs.empty",
    EMPTY_DESCRIPTION => "collapsedTabs.emptyDescription",
    LOAD_FAILED => "collapsedTabs.loadFailed",
    SAVE_FAILED => "collapsedTabs.saveFailed",
}
