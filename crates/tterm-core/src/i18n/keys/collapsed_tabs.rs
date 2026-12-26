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
    // The count is a plural form; the name is the set's own title.
    SET_TITLE_NAMED => "collapsedTabs.setTitleNamed",
    CLEAR_ALL => "collapsedTabs.clearAll",
    CLEAR_UNPINNED => "collapsedTabs.clearUnpinned",
    CLEAR_CONFIRM => "collapsedTabs.clearConfirm",
    PIN_SET => "collapsedTabs.pinSet",
    UNPIN_SET => "collapsedTabs.unpinSet",
    PIN_TAB => "collapsedTabs.pinTab",
    UNPIN_TAB => "collapsedTabs.unpinTab",
    FILTER_ALL => "collapsedTabs.filterAll",
    FILTER_PINNED => "collapsedTabs.filterPinned",
    RENAME_SET => "collapsedTabs.renameSet",
    RENAME_PLACEHOLDER => "collapsedTabs.renamePlaceholder",
    EMPTY => "collapsedTabs.empty",
    EMPTY_DESCRIPTION => "collapsedTabs.emptyDescription",
    EMPTY_PINNED => "collapsedTabs.emptyPinned",
    EMPTY_PINNED_DESCRIPTION => "collapsedTabs.emptyPinnedDescription",
    SEARCH => "collapsedTabs.search",
    SEARCH_PLACEHOLDER => "collapsedTabs.searchPlaceholder",
    EMPTY_SEARCH => "collapsedTabs.emptySearch",
    EMPTY_SEARCH_DESCRIPTION => "collapsedTabs.emptySearchDescription",
    LOAD_FAILED => "collapsedTabs.loadFailed",
    SAVE_FAILED => "collapsedTabs.saveFailed",
    FALLBACK_TOAST_TITLE => "collapsedTabs.fallbackToastTitle",
    // The count is a plural form; `total` names every reopened tab.
    FALLBACK_TOAST_SUMMARY => "collapsedTabs.fallbackToastSummary",
    FALLBACK_MISSING_DIR => "collapsedTabs.fallbackMissingDir",
    FALLBACK_UNAVAILABLE_SHELL => "collapsedTabs.fallbackUnavailableShell",
    FALLBACK_BOTH => "collapsedTabs.fallbackBoth",
}
