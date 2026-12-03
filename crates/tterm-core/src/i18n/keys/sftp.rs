//! Catalogue keys for the SFTP drawer.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The drawer itself, and the header button that toggles it.
    TITLE => "sessionHeader.sftp",
    TOGGLE_TOOLTIP => "keymap.actions.sftp.toggle",
    CLOSE => "sftp.actions.close",
    // Navigation.
    BACK => "sftp.actions.back",
    FORWARD => "sftp.actions.forward",
    UP => "sftp.actions.up",
    REFRESH => "sftp.actions.refresh",
    HOME => "sftp.startDirectory.home",
    PATH_LABEL => "sftp.path.label",
    PATH_PLACEHOLDER => "sftp.path.edit",
    PATH_GO => "sftp.path.go",
    PATH_CANCEL => "sftp.path.cancel",
    // View controls and the table's columns.
    SHOW_HIDDEN => "sftp.actions.showHidden",
    HIDE_HIDDEN => "sftp.actions.hideHidden",
    COLUMN_NAME => "sftp.columns.name",
    COLUMN_MODIFIED => "sftp.columns.modified",
    COLUMN_SIZE => "sftp.columns.size",
    COLUMN_KIND => "sftp.columns.kind",
    COLUMN_PERMISSIONS => "sftp.columns.permissions",
    COLUMN_OWNER => "sftp.columns.owner",
    SORT_BY => "sftp.columns.sortBy",
    KIND_FILE => "sftp.kinds.file",
    KIND_FOLDER => "sftp.kinds.folder",
    KIND_SYMLINK => "sftp.kinds.symlink",
    // States. A folder emptied by hiding dotfiles shows `EMPTY` with
    // `SHOW_HIDDEN`, since the hidden rows are what an empty table would
    // otherwise not explain.
    LOADING => "sftp.loading",
    EMPTY => "sftp.emptyDescription",
    EMPTY_HINT => "sftp.emptyHint",
    EMPTY_FILTERED => "sftp.search.noResults",
    EMPTY_FILTERED_HINT => "sftp.search.noResultsHint",
    ITEM_SUMMARY => "sftp.itemSummary",
    RETRY => "sftp.retry",
    REFRESHED => "sftp.refreshed",
    CONNECTION_REQUIRED => "sftp.errors.missingConnection",
    NOT_READY => "sftp.errors.notReady",
}
