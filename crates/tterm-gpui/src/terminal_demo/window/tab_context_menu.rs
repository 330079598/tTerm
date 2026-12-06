//! The tab strip's right-click menu.
//!
//! The strip and the two singleton page tabs only report which entry was
//! right-clicked and where. This controller builds the localized rows for that
//! entry, runs the chosen row against the window and owns the one menu entity
//! the window root paints, so a replacement menu never leaves the previous one
//! on screen.

use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_ui::components::context_menu::{ContextMenu, MenuAction, MenuIcon};
use tterm_ui::tokens::theme::Theme;

use super::Prototype;
use super::split_state::Edge;
use super::tab_close_guard::CloseKind;
use crate::locale::Locale;

#[cfg(test)]
mod tests;

/// The id the tab menu is opened with.
const MENU_ID: &str = "tab-context-menu";

/// The row ids the tab menu carries.
const NEW: &str = "new";
const REOPEN_CLOSED: &str = "reopen-closed";
const DUPLICATE: &str = "duplicate";
const RENAME: &str = "rename";
const MOVE_TO_NEW_TAB: &str = "move-to-new-tab";
const SPLIT_RIGHT: &str = "split-right";
const SPLIT_DOWN: &str = "split-down";
const UNSPLIT: &str = "unsplit";
const LAYOUT_TEMPLATES: &str = "layout-templates";
const CLOSE: &str = "close";
const CLOSE_OTHERS: &str = "close-others";
const CLOSE_LEFT: &str = "close-left";
const CLOSE_RIGHT: &str = "close-right";

/// The strip entry a tab menu was opened on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TabMenuTarget {
    /// A session card, named by the pane that had its focus.
    Session(usize),
    /// The singleton settings page.
    Settings,
    /// The singleton Port Forwarding page.
    Tunnels,
}

/// The window facts a session menu's rows depend on.
///
/// The page tabs offer the same rows whatever the window holds, so their menu
/// reads the shared facts and no session state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TabMenuState {
    /// The clicked card holds more than one pane.
    is_split: bool,
    /// The clicked card's pane is a live default shell.
    live_default_shell: bool,
    /// The window holds more than one tab, so closing one leaves a window.
    closable: bool,
    /// The number of cards the strip shows.
    cards: usize,
    /// The clicked card's position in the strip.
    index: usize,
    /// Reopen Closed Tab has a closing to undo.
    can_reopen: bool,
    /// The chord each row shows beside its label.
    shortcuts: TabMenuShortcuts,
}

/// The chords the tab menu shows, read from the window's keymap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct TabMenuShortcuts {
    rename: Option<String>,
    duplicate: Option<String>,
    reopen: Option<String>,
    move_to_new_tab: Option<String>,
    close: Option<String>,
    split_right: Option<String>,
    split_down: Option<String>,
    unsplit: Option<String>,
}

impl TabMenuShortcuts {
    /// Reads the chords the shared keymap binds to each row's action.
    pub(super) fn read(prototype: &Prototype) -> Self {
        let keymap = &prototype.factory.keymap;
        Self {
            rename: keymap.chord_for(KeymapActionId::TabsRenameActive),
            duplicate: keymap.chord_for(KeymapActionId::TabsDuplicateActive),
            reopen: keymap.chord_for(KeymapActionId::TabsReopenClosed),
            move_to_new_tab: keymap.chord_for(KeymapActionId::WorkspaceMovePaneToNewTab),
            close: keymap.chord_for(KeymapActionId::TabsCloseActive),
            split_right: keymap.chord_for(KeymapActionId::WorkspaceSplitRight),
            split_down: keymap.chord_for(KeymapActionId::WorkspaceSplitBelow),
            unsplit: keymap.chord_for(KeymapActionId::WorkspaceRestoreSingleGroup),
        }
    }
}

impl TabMenuState {
    /// Reads the facts for the card whose focused pane is `tab`.
    pub(super) fn new(prototype: &Prototype, tab: usize) -> Self {
        let cards = prototype.splits.card_active_ids();
        Self {
            is_split: prototype.splits.is_split(tab),
            live_default_shell: prototype
                .tabs
                .get(tab)
                .is_some_and(super::WindowTab::live_default_shell),
            closable: prototype.tabs.len() > 1,
            cards: cards.len(),
            index: cards.iter().position(|card| *card == tab).unwrap_or(0),
            can_reopen: prototype.has_closed_tabs(),
            shortcuts: TabMenuShortcuts::read(prototype),
        }
    }

    /// Reads the facts a page tab's menu shows.
    pub(super) fn page(prototype: &Prototype) -> Self {
        Self {
            can_reopen: prototype.has_closed_tabs(),
            shortcuts: TabMenuShortcuts::read(prototype),
            ..Self::default()
        }
    }
}

/// Which session cards a close row removes, apart from the clicked one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseRange {
    Others,
    Left,
    Right,
}

/// The one tab context menu a window can show.
pub(super) struct TabContextMenu {
    menu: Option<Entity<ContextMenu>>,
}

impl TabContextMenu {
    /// Creates a window with no tab menu open.
    pub(super) fn new() -> Self {
        Self { menu: None }
    }

    /// Replaces the palette, including one menu that is already open.
    pub(super) fn set_theme(&mut self, theme: Theme, cx: &mut App) {
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
        }
    }

    /// Closes the open menu and restores the focus it took.
    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
    }

    /// The menu as a window-level child, while the slot still holds one.
    pub(super) fn element(&self) -> Option<Entity<ContextMenu>> {
        self.menu.clone()
    }

    /// Whether a menu is on screen; the window test asserts the gesture opened one.
    #[cfg(test)]
    pub(super) fn is_open(&self, cx: &App) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_open())
    }

    /// The id of the open menu; the window test names it.
    #[cfg(test)]
    pub(super) fn menu_id(&self, cx: &App) -> Option<SharedString> {
        self.menu.as_ref().map(|menu| menu.read(cx).id()).cloned()
    }
}

impl Prototype {
    /// Opens the strip menu for `target`, replacing one already showing.
    pub(super) fn open_tab_context_menu(
        &mut self,
        target: TabMenuTarget,
        origin: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.tab_context_menu.dismiss(window, cx);
        let rows = tab_actions(self, target, cx);
        let theme = self.ui.theme;
        let controller = cx.entity().downgrade();
        let actor = controller.clone();
        let menu = cx.new(|cx| {
            ContextMenu::new(MENU_ID, origin, rows, theme, window, cx)
                .on_action(move |action, window, cx| {
                    let _ = actor.update(cx, |prototype, cx| {
                        prototype.run_tab_menu_action(target, action, window, cx);
                    });
                })
                .on_close(move |_, cx| {
                    let _ = controller.update(cx, |prototype, cx| {
                        // A replacement menu may already be open; only clear
                        // the slot while the closed menu is still ours.
                        if prototype
                            .ui
                            .tab_context_menu
                            .menu
                            .as_ref()
                            .is_some_and(|menu| !menu.read(cx).is_open())
                        {
                            prototype.ui.tab_context_menu.menu = None;
                            cx.notify();
                        }
                    });
                })
        });
        self.ui.tab_context_menu.menu = Some(menu);
        cx.notify();
    }

    /// Runs the row the tab menu activated against this window.
    fn run_tab_menu_action(
        &mut self,
        target: TabMenuTarget,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            NEW => self.new_tab(window, cx),
            REOPEN_CLOSED => {
                self.reopen_closed_tab(window, cx);
            }
            DUPLICATE => {
                if let TabMenuTarget::Session(tab) = target {
                    self.duplicate_tab(tab, window, cx);
                }
            }
            RENAME => {
                if let TabMenuTarget::Session(tab) = target {
                    self.open_tab_rename(tab, window, cx);
                }
            }
            MOVE_TO_NEW_TAB => {
                if let TabMenuTarget::Session(tab) = target {
                    self.move_pane_to_new_tab(tab, window, cx);
                }
            }
            SPLIT_RIGHT => self.split_menu_target(target, Edge::Right, window, cx),
            SPLIT_DOWN => self.split_menu_target(target, Edge::Bottom, window, cx),
            UNSPLIT => self.unsplit_menu_target(target, window, cx),
            LAYOUT_TEMPLATES => {
                if let TabMenuTarget::Session(tab) = target {
                    self.open_layout_templates_for(tab, window, cx);
                }
            }
            CLOSE => self.close_menu_target(target, window, cx),
            CLOSE_OTHERS => self.close_menu_cards(target, CloseRange::Others, window, cx),
            CLOSE_LEFT => self.close_menu_cards(target, CloseRange::Left, window, cx),
            CLOSE_RIGHT => self.close_menu_cards(target, CloseRange::Right, window, cx),
            _ => {}
        }
    }

    /// Splits the card the menu opened on after making it the active one.
    fn split_menu_target(
        &mut self,
        target: TabMenuTarget,
        edge: Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TabMenuTarget::Session(tab) = target else {
            return;
        };
        if self.activate_menu_card(tab, window, cx) {
            self.split_shell(edge, window, cx);
        }
    }

    /// Gives every pane of the clicked card a card of its own.
    fn unsplit_menu_target(
        &mut self,
        target: TabMenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TabMenuTarget::Session(tab) = target else {
            return;
        };
        if self.activate_menu_card(tab, window, cx) {
            self.restore_single_group(window, cx);
        }
    }

    /// Makes the card the menu opened on the active one and reports whether it
    /// still exists.
    fn activate_menu_card(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tabs.get(tab).is_none() {
            return false;
        }
        if self.tabs.active_id() != tab || self.settings_is_open() || self.tunnel_page_is_open() {
            self.select_tab(tab, window, cx);
        }
        self.tabs.active_id() == tab
    }

    /// Closes the entry the menu was opened on.
    fn close_menu_target(
        &mut self,
        target: TabMenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            TabMenuTarget::Session(tab) => self.close_menu_card(tab, window, cx),
            TabMenuTarget::Settings => {
                self.close_settings(window, cx);
            }
            TabMenuTarget::Tunnels => self.close_tunnel_page(window, cx),
        }
    }

    /// Closes every pane of the card holding `tab`.
    ///
    /// A card that is all the window holds gives up its focused pane instead,
    /// so the strip never leaves the window without a session.
    fn close_menu_card(&mut self, tab: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_card(tab, window, cx);
    }

    /// Closes the cards on one side of the card the menu was opened on.
    fn close_menu_cards(
        &mut self,
        target: TabMenuTarget,
        range: CloseRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TabMenuTarget::Session(tab) = target else {
            return;
        };
        let cards = self.splits.card_active_ids();
        let Some(index) = cards.iter().position(|card| *card == tab) else {
            return;
        };
        let closing = match range {
            CloseRange::Others => cards
                .iter()
                .copied()
                .filter(|card| *card != tab)
                .collect::<Vec<_>>(),
            CloseRange::Left => cards[..index].to_vec(),
            CloseRange::Right => cards[index + 1..].to_vec(),
        };
        // Collect the panes before closing anything: a close renumbers the
        // cards, but the panes it removes keep their ids.
        let panes = closing
            .iter()
            .flat_map(|card| self.splits.card_panes(*card))
            .collect();
        self.close_menu_panes(panes, window, cx);
    }

    /// Closes the panes that still exist, in the order it receives them.
    fn close_menu_panes(&mut self, panes: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close_panes(CloseKind::Batch, panes, window, cx);
    }
}

/// Builds the rows for one target from the window's current state.
fn tab_actions(prototype: &Prototype, target: TabMenuTarget, cx: &App) -> Vec<MenuAction> {
    let state = match target {
        TabMenuTarget::Session(tab) => TabMenuState::new(prototype, tab),
        TabMenuTarget::Settings | TabMenuTarget::Tunnels => TabMenuState::page(prototype),
    };
    actions(prototype.ui.locale.read(cx), target, state)
}

/// Builds the localized rows for one menu target.
pub(super) fn actions(
    locale: &Locale,
    target: TabMenuTarget,
    state: TabMenuState,
) -> Vec<MenuAction> {
    match target {
        TabMenuTarget::Session(_) => session_actions(locale, state),
        TabMenuTarget::Settings | TabMenuTarget::Tunnels => page_actions(locale, &state),
    }
}

/// The rows of a session card: opening, copying, splitting and the closes.
fn session_actions(locale: &Locale, state: TabMenuState) -> Vec<MenuAction> {
    let chords = &state.shortcuts;
    let mut rows = vec![row(
        label(locale, keys::window::CONTEXT_NEW_TAB),
        NEW,
        Some(MenuIcon::Plus),
        None,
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
    // that is already split has nowhere to put another row of panes.
    if state.live_default_shell && !state.is_split {
        rows.push(row(
            label(locale, keys::window::CONTEXT_SPLIT_RIGHT),
            SPLIT_RIGHT,
            None,
            chords.split_right.as_deref(),
        ));
        rows.push(row(
            label(locale, keys::window::CONTEXT_SPLIT_DOWN),
            SPLIT_DOWN,
            None,
            chords.split_down.as_deref(),
        ));
    }
    if state.is_split {
        rows.push(row(
            label(locale, keys::window::WORKSPACE_UNSPLIT),
            UNSPLIT,
            None,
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
        None,
        None,
    ));
    rows.push(row(
        label(locale, keys::window::CONTEXT_RENAME_TAB),
        RENAME,
        Some(MenuIcon::Edit),
        chords.rename.as_deref(),
    ));
    rows.push(separator());
    let mut close = row(
        label(locale, keys::window::CONTEXT_CLOSE_TAB),
        CLOSE,
        Some(MenuIcon::Close),
        chords.close.as_deref(),
    );
    close.disabled = !state.closable;
    rows.push(close);
    if state.cards > 1 {
        rows.push(row(
            label(locale, keys::window::CONTEXT_CLOSE_OTHER_TABS),
            CLOSE_OTHERS,
            None,
            None,
        ));
    }
    if state.index > 0 {
        rows.push(row(
            label(locale, keys::window::CONTEXT_CLOSE_TABS_TO_LEFT),
            CLOSE_LEFT,
            None,
            None,
        ));
    }
    if state.index + 1 < state.cards {
        rows.push(row(
            label(locale, keys::window::CONTEXT_CLOSE_TABS_TO_RIGHT),
            CLOSE_RIGHT,
            None,
            None,
        ));
    }
    rows
}

/// The rows of a page tab: it can open a session, reopen one or close itself.
fn page_actions(locale: &Locale, state: &TabMenuState) -> Vec<MenuAction> {
    let mut reopen = row(
        label(locale, keys::window::CONTEXT_REOPEN_CLOSED_TAB),
        REOPEN_CLOSED,
        Some(MenuIcon::Reopen),
        state.shortcuts.reopen.as_deref(),
    );
    reopen.disabled = !state.can_reopen;
    vec![
        row(
            label(locale, keys::window::CONTEXT_NEW_TAB),
            NEW,
            Some(MenuIcon::Plus),
            None,
        ),
        reopen,
        separator(),
        row(
            label(locale, keys::window::CONTEXT_CLOSE_TAB),
            CLOSE,
            Some(MenuIcon::Close),
            state.shortcuts.close.as_deref(),
        ),
    ]
}

/// One enabled row with its optional icon and shortcut.
fn row(
    label: SharedString,
    action: &str,
    icon: Option<MenuIcon>,
    shortcut: Option<&str>,
) -> MenuAction {
    MenuAction {
        label,
        action: action.into(),
        icon,
        separator: false,
        disabled: false,
        shortcut: shortcut.map(SharedString::from),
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

/// Reads one label in the window's language. A missing catalogue entry falls
/// back to the key name so the gap is visible instead of blank.
fn label(locale: &Locale, key: TranslationKey) -> SharedString {
    locale
        .text(key)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a tab menu label: {error}");
            key.as_str().to_string()
        })
        .into()
}
