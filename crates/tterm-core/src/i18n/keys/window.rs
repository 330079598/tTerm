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
    WORKSPACE_UNSPLIT => "workspace.unsplit",
    CONTEXT_NEW_TAB => "contextMenu.newTab",
    CONTEXT_SPLIT_RIGHT => "contextMenu.splitRight",
    CONTEXT_SPLIT_DOWN => "contextMenu.splitDown",
    CONTEXT_CLOSE_TAB => "contextMenu.closeTab",
    CONTEXT_CLOSE_OTHER_TABS => "contextMenu.closeOtherTabs",
    CONTEXT_CLOSE_TABS_TO_LEFT => "contextMenu.closeTabsToLeft",
    CONTEXT_CLOSE_TABS_TO_RIGHT => "contextMenu.closeTabsToRight",
}
