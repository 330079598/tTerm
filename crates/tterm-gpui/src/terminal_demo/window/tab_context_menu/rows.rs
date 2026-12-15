//! The rows the tab strip's menu offers for each entry.
//!
//! The window reads its state in [`super`], which decides which rows apply;
//! this module turns that state into the localized rows and their order, so
//! the controller holds only the dispatch of the chosen row.

use gpui_kit::SharedString;
use tterm_core::i18n::keys;
use tterm_ui::components::context_menu::{MenuAction, MenuIcon};

use super::{TabMenuState, label, row};
use crate::locale::Locale;

/// The row ids the tab menu carries.
pub(super) const NEW: &str = "new";
pub(super) const REOPEN_CLOSED: &str = "reopen-closed";
pub(super) const DUPLICATE: &str = "duplicate";
pub(super) const RENAME: &str = "rename";
pub(super) const EDIT_CONNECTION: &str = "edit-connection";
pub(super) const PIN_HEADER: &str = "pin-header";
pub(super) const UNPIN_HEADER: &str = "unpin-header";
pub(super) const MOVE_TO_NEW_TAB: &str = "move-to-new-tab";
pub(super) const SPLIT_RIGHT: &str = "split-right";
pub(super) const SPLIT_DOWN: &str = "split-down";
pub(super) const UNSPLIT: &str = "unsplit";
pub(super) const LAYOUT_TEMPLATES: &str = "layout-templates";
/// The row that puts a card away in the collapsed tabs.
pub(super) const COLLAPSE_TAB: &str = "collapse-tab";
pub(super) const CLOSE: &str = "close";
pub(super) const CLOSE_OTHERS: &str = "close-others";
pub(super) const CLOSE_LEFT: &str = "close-left";
pub(super) const CLOSE_RIGHT: &str = "close-right";

/// The rows of a session card: opening, copying, splitting and the closes.
pub(super) fn session_actions(locale: &Locale, state: TabMenuState) -> Vec<MenuAction> {
    let chords = &state.shortcuts;
    let mut rows = vec![row(
        label(locale, keys::window::CONTEXT_NEW_TAB),
        NEW,
        Some(MenuIcon::Plus),
        chords.new_tab.as_deref(),
    )];
    let mut reopen = row(
        label(locale, keys::window::CONTEXT_REOPEN_CLOSED_TAB),
        REOPEN_CLOSED,
        Some(MenuIcon::Reopen),
        chords.reopen.as_deref(),
    );
    reopen.disabled = !state.can_reopen;
    rows.push(reopen);
    rows.push(row(
        label(locale, keys::window::CONTEXT_DUPLICATE_TAB),
        DUPLICATE,
        Some(MenuIcon::Duplicate),
        chords.duplicate.as_deref(),
    ));
    // Only a live default shell has a session a new pane can copy, and a card
    // that is already split has nowhere to put another row of panes. The menu
    // has no split glyph, so the copy and pop-out icons stand in for it.
    if state.live_default_shell && !state.is_split {
        rows.push(row(
            label(locale, keys::window::CONTEXT_SPLIT_RIGHT),
            SPLIT_RIGHT,
            Some(MenuIcon::Duplicate),
            chords.split_right.as_deref(),
        ));
        rows.push(row(
            label(locale, keys::window::CONTEXT_SPLIT_DOWN),
            SPLIT_DOWN,
            Some(MenuIcon::Copy),
            chords.split_down.as_deref(),
        ));
    }
    if state.is_split {
        rows.push(row(
            label(locale, keys::window::WORKSPACE_UNSPLIT),
            UNSPLIT,
            // Every pane of the card pops out into a tab of its own.
            Some(MenuIcon::MoveOut),
            chords.unsplit.as_deref(),
        ));
        rows.push(row(
            label(locale, keys::window::WORKSPACE_MOVE_PANE_TO_NEW_TAB),
            MOVE_TO_NEW_TAB,
            Some(MenuIcon::MoveOut),
            chords.move_to_new_tab.as_deref(),
        ));
    }
    rows.push(row(
        label(locale, keys::LAYOUT_TEMPLATES_OPEN),
        LAYOUT_TEMPLATES,
        Some(MenuIcon::Star),
        chords.layout_templates.as_deref(),
    ));
    rows.push(row(
        label(locale, keys::window::CONTEXT_EDIT_TAB),
        RENAME,
        Some(MenuIcon::Edit),
        chords.rename.as_deref(),
    ));
    // `getTabConnectionMenuAction` offers one row for an SSH tab: editing the
    // profile it came from, or saving the quick connection as one. No chord is
    // shown because this menu has no keybinding for either action here.
    if let Some(connection) = state.connection {
        rows.push(row(
            label(locale, connection.label()),
            EDIT_CONNECTION,
            Some(MenuIcon::Edit),
            None,
        ));
    }
    // `getTabPinMenuAction` offers one row for an SSH tab, named after what
    // the press does. The menu has no pin glyph, so the chain stands for the
    // connection header it pins.
    if state.ssh {
        let (key, action) = if state.header_pinned {
            (keys::window::CONTEXT_UNPIN_CONNECTION_HEADER, UNPIN_HEADER)
        } else {
            (keys::window::CONTEXT_PIN_CONNECTION_HEADER, PIN_HEADER)
        };
        rows.push(row(label(locale, key), action, Some(MenuIcon::Link), None));
    }
    if let Some(recording) = state.log_recording {
        rows.extend(super::super::tab_log::menu_rows(locale, recording));
    }
    rows.push(separator());
    // A collapsed card waits in the panel instead of closing, so it sits
    // with the closes at the bottom of the menu, as `TabItem.tsx` offers it.
    rows.push(row(
        label(locale, keys::window::CONTEXT_COLLAPSE_TAB),
        COLLAPSE_TAB,
        Some(MenuIcon::CollapseTab),
        None,
    ));
    // The close chord closes the focused pane, not the whole split, so a
    // split card shows no chord on its Close Tab row.
    rows.extend(close_rows(locale, &state, !state.is_split));
    rows
}

/// The rows of a page tab: it can open a session, reopen one and close itself
/// or its neighbours, like a session card does.
pub(super) fn page_actions(locale: &Locale, state: &TabMenuState) -> Vec<MenuAction> {
    let mut reopen = row(
        label(locale, keys::window::CONTEXT_REOPEN_CLOSED_TAB),
        REOPEN_CLOSED,
        Some(MenuIcon::Reopen),
        state.shortcuts.reopen.as_deref(),
    );
    reopen.disabled = !state.can_reopen;
    let mut rows = vec![
        row(
            label(locale, keys::window::CONTEXT_NEW_TAB),
            NEW,
            Some(MenuIcon::Plus),
            state.shortcuts.new_tab.as_deref(),
        ),
        reopen,
        separator(),
    ];
    rows.extend(close_rows(locale, state, true));
    rows
}

/// The four closing rows, always in the same order.
///
/// A row that cannot apply is `disabled` rather than left out, as
/// `getTabCloseMenuActions` does in `tabClosing.ts`.
fn close_rows(locale: &Locale, state: &TabMenuState, close_shortcut: bool) -> Vec<MenuAction> {
    let chords = &state.shortcuts;
    let close_chord = if close_shortcut {
        chords.close.as_deref()
    } else {
        None
    };
    let mut close = row(
        label(locale, keys::window::CONTEXT_CLOSE_TAB),
        CLOSE,
        Some(MenuIcon::Close),
        close_chord,
    );
    close.disabled = !state.closable;
    vec![
        close,
        gated(
            label(locale, keys::window::CONTEXT_CLOSE_OTHER_TABS),
            CLOSE_OTHERS,
            !state.close_others,
        ),
        gated(
            label(locale, keys::window::CONTEXT_CLOSE_TABS_TO_LEFT),
            CLOSE_LEFT,
            !state.close_left,
        ),
        gated(
            label(locale, keys::window::CONTEXT_CLOSE_TABS_TO_RIGHT),
            CLOSE_RIGHT,
            !state.close_right,
        ),
    ]
}

/// One iconless close row, disabled while it cannot apply.
fn gated(label: SharedString, action: &str, disabled: bool) -> MenuAction {
    MenuAction {
        label,
        action: action.into(),
        icon: None,
        separator: false,
        disabled,
        shortcut: None,
    }
}

/// The divider between the layout rows and the closing rows.
fn separator() -> MenuAction {
    MenuAction {
        label: SharedString::default(),
        action: SharedString::default(),
        icon: None,
        separator: true,
        disabled: false,
        shortcut: None,
    }
}
