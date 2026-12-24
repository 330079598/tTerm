//! Catalogue keys for the window controls, the workspace pane controls and the
//! tab context menu.
//!
//! These keys sit in their own module because the registry in [`super`]
//! is at its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    CONTROLS => "window.controls",
    MINIMIZE => "window.minimize",
    MAXIMIZE => "window.maximize",
    CLOSE => "window.close",
    WORKSPACE_PANE_COUNT => "workspace.paneCount",
    WORKSPACE_PANE_ZOOMED => "workspace.paneZoomed",
    WORKSPACE_SPLIT_RIGHT => "workspace.splitRight",
    WORKSPACE_SPLIT_DOWN => "workspace.splitDown",
    WORKSPACE_UNSPLIT => "workspace.unsplit",
    WORKSPACE_ZOOM_PANE => "workspace.zoomPane",
    WORKSPACE_UNZOOM_PANE => "workspace.unzoomPane",
    WORKSPACE_CLOSE_PANE => "workspace.closePane",
    CONTEXT_NEW_TAB => "contextMenu.newTab",
    CONTEXT_COLLAPSE_TAB => "contextMenu.collapseTab",
    CONTEXT_SPLIT_RIGHT => "contextMenu.splitRight",
    CONTEXT_SPLIT_DOWN => "contextMenu.splitDown",
    CONTEXT_CLOSE_TAB => "contextMenu.closeTab",
    CONTEXT_CLOSE_OTHER_TABS => "contextMenu.closeOtherTabs",
    CONTEXT_CLOSE_TABS_TO_LEFT => "contextMenu.closeTabsToLeft",
    CONTEXT_CLOSE_TABS_TO_RIGHT => "contextMenu.closeTabsToRight",
    CONTEXT_RENAME_TAB => "contextMenu.renameTab",
    CONTEXT_EDIT_TAB => "contextMenu.editTab",
    CONTEXT_EDIT_CONNECTION => "contextMenu.editConnection",
    CONTEXT_SAVE_CONNECTION => "contextMenu.saveConnection",
    CONTEXT_PIN_CONNECTION_HEADER => "contextMenu.pinConnectionHeader",
    CONTEXT_UNPIN_CONNECTION_HEADER => "contextMenu.unpinConnectionHeader",
    CONTEXT_DUPLICATE_TAB => "contextMenu.duplicateTab",
    CONTEXT_REOPEN_CLOSED_TAB => "contextMenu.reopenClosedTab",
    WORKSPACE_MOVE_PANE_TO_NEW_TAB => "workspace.movePaneToNewTab",
    WORKSPACE_CLOSE_SPLIT_TAB_TITLE => "workspace.closeSplitTabTitle",
    WORKSPACE_CLOSE_SPLIT_TAB_DESCRIPTION => "workspace.closeSplitTabDescription",
    WORKSPACE_CLOSE_SPLIT_TAB_CONFIRM => "workspace.closeSplitTabConfirm",
    TABS_CLOSE_ACTIVE_TRANSFER_TITLE => "tabs.closeActiveTransferTitle",
    TABS_CLOSE_ACTIVE_TRANSFER_DESCRIPTION => "tabs.closeActiveTransferDescription",
    TABS_CLOSE_ACTIVE_TRANSFER_CONFIRM => "tabs.closeActiveTransferConfirm",
    RENAME_TITLE => "rename.title",
    RENAME_EDIT_TITLE => "rename.editTitle",
    RENAME_NEW_NAME => "rename.newName",
    RENAME_CANCEL => "rename.cancel",
    RENAME_CONFIRM => "rename.confirm",
    RENAME_SAVE => "rename.save",
    RENAME_USE_AUTO_TITLE => "rename.useAutoTitle",
}
