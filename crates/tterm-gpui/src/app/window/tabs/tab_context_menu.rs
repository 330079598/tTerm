//! The tab strip's right-click menu.
//!
//! The strip and the two singleton page tabs only report which entry was
//! right-clicked and where. This controller reads the facts those rows depend
//! on, runs the chosen row against the window and owns the one menu entity the
//! window root paints, so a replacement menu never leaves the previous one on
//! screen. The rows themselves are built in [`rows`].

use gpui_kit::{App, AppContext as _, Context, Entity, SharedString, Window};
use tterm_core::connections::quick_connect::draft_profile_from_tab;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::tab::{Tab, TabType};
use tterm_core::workspace::tab_menu_actions::tab_connection_action_label;
use tterm_ui::components::context_menu::{ContextMenu, MenuAction, MenuIcon};
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::app::window::connections::connection_header::set_connection_header_pinned;
use crate::app::window::session::split_state::Edge;
use crate::app::window::tabs::tab_close_guard::CloseKind;
use crate::locale::Locale;

#[cfg(test)]
mod tests;

mod rows;

use self::rows::{
    CLOSE, CLOSE_LEFT, CLOSE_OTHERS, CLOSE_RIGHT, COLLAPSE_TAB, DUPLICATE, EDIT_CONNECTION,
    LAYOUT_TEMPLATES, MOVE_TO_NEW_TAB, NEW, PIN_HEADER, RENAME, REOPEN_CLOSED, SPLIT_DOWN,
    SPLIT_RIGHT, UNPIN_HEADER, UNSPLIT,
};

/// The id the tab menu is opened with.
const MENU_ID: &str = "tab-context-menu";

/// The strip entry a tab menu was opened on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum TabMenuTarget {
    /// A session card, named by the pane that had its focus.
    Session(usize),
    /// The singleton settings page.
    Settings,
    /// The singleton Port Forwarding page.
    Tunnels,
}

/// The window facts a tab menu's rows depend on.
///
/// A session card reads its own panes and connection; a page tab reads how
/// many session cards and page tabs surround it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app::window) struct TabMenuState {
    /// The clicked card holds more than one pane.
    is_split: bool,
    /// The clicked card's pane can start a session of its kind when split.
    duplicable: bool,
    /// The window holds more than one tab, so closing this one leaves a window.
    closable: bool,
    /// The clicked card is an SSH session, so it has a connection header.
    ssh: bool,
    /// Whether the clicked card's session is being logged; `None` while it has
    /// no session, which leaves the log rows out.
    log_recording: Option<bool>,
    /// The saved-connection row an SSH card offers.
    connection: Option<TabConnectionAction>,
    /// The SSH header is pinned, which turns the pin row into its unpin form.
    header_pinned: bool,
    /// Close Other Tabs has at least one tab it can close.
    close_others: bool,
    /// Close Tabs to the Left has at least one tab it can close.
    close_left: bool,
    /// Close Tabs to the Right has at least one tab it can close.
    close_right: bool,
    /// Reopen Closed Tab has a closing to undo.
    can_reopen: bool,
    /// The chord each row shows beside its label.
    shortcuts: TabMenuShortcuts,
}

/// The chords the tab menu shows, read from the window's keymap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::app::window) struct TabMenuShortcuts {
    new_tab: Option<String>,
    rename: Option<String>,
    duplicate: Option<String>,
    reopen: Option<String>,
    move_to_new_tab: Option<String>,
    close: Option<String>,
    split_right: Option<String>,
    split_down: Option<String>,
    unsplit: Option<String>,
    layout_templates: Option<String>,
}

impl TabMenuShortcuts {
    /// Reads the chords the shared keymap binds to each row's action.
    pub(in crate::app::window) fn read(prototype: &Prototype) -> Self {
        let keymap = &prototype.factory.keymap;
        Self {
            new_tab: keymap.chord_for(KeymapActionId::WorkspaceNewTab),
            rename: keymap.chord_for(KeymapActionId::TabsRenameActive),
            duplicate: keymap.chord_for(KeymapActionId::TabsDuplicateActive),
            reopen: keymap.chord_for(KeymapActionId::TabsReopenClosed),
            move_to_new_tab: keymap.chord_for(KeymapActionId::WorkspaceMovePaneToNewTab),
            close: keymap.chord_for(KeymapActionId::TabsCloseActive),
            split_right: keymap.chord_for(KeymapActionId::WorkspaceSplitRight),
            split_down: keymap.chord_for(KeymapActionId::WorkspaceSplitBelow),
            unsplit: keymap.chord_for(KeymapActionId::WorkspaceRestoreSingleGroup),
            layout_templates: keymap.chord_for(KeymapActionId::WorkspaceChooseLayout),
        }
    }
}

impl TabMenuState {
    /// Reads the facts for the card whose focused pane is `tab`.
    pub(in crate::app::window) fn new(prototype: &Prototype, tab: usize) -> Self {
        let cards = prototype.splits.card_active_ids();
        let index = cards.iter().position(|card| *card == tab).unwrap_or(0);
        let entry = prototype.tabs.get(tab);
        Self {
            is_split: prototype.splits.is_split(tab),
            duplicable: entry.is_some_and(crate::app::window::WindowTab::can_split),
            closable: prototype.tabs.len() > 1,
            ssh: entry.is_some_and(|entry| entry.saved.tab_type == TabType::Ssh),
            log_recording: entry
                .and_then(|entry| crate::app::window::tabs::tab_log::row_state(prototype, entry)),
            connection: entry.and_then(|entry| connection_action(entry.saved())),
            // A tab that never chose stays pinned, as the strip itself does.
            header_pinned: entry
                .is_none_or(|entry| entry.saved.connection_header_pinned != Some(false)),
            close_others: cards.len() > 1,
            close_left: index > 0,
            close_right: index + 1 < cards.len(),
            can_reopen: prototype.has_closed_tabs(),
            shortcuts: TabMenuShortcuts::read(prototype),
        }
    }

    /// Reads the facts a page tab's menu shows.
    ///
    /// A page tab sits after the session cards, so a batch close to the left
    /// covers those cards and the page tabs before it.
    pub(in crate::app::window) fn page(prototype: &Prototype, target: TabMenuTarget) -> Self {
        let sessions = prototype.splits.card_active_ids().len();
        let tunnel_open = prototype.tunnel_tab_is_open();
        let settings_open = prototype.settings_tab_is_open();
        let (close_others, close_left, close_right) = match target {
            TabMenuTarget::Tunnels => (sessions > 1 || settings_open, sessions > 1, settings_open),
            TabMenuTarget::Settings => (
                sessions > 1 || tunnel_open,
                sessions > 1 || tunnel_open,
                false,
            ),
            TabMenuTarget::Session(_) => (false, false, false),
        };
        Self {
            closable: true,
            close_others,
            close_left,
            close_right,
            can_reopen: prototype.has_closed_tabs(),
            shortcuts: TabMenuShortcuts::read(prototype),
            ..Self::default()
        }
    }
}

/// Which saved-connection row an SSH card offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum TabConnectionAction {
    /// The card came from a saved profile and can edit it.
    Edit,
    /// The card has no saved profile and can save one.
    Save,
}

impl TabConnectionAction {
    /// The row's label key.
    fn label(self) -> TranslationKey {
        match self {
            Self::Edit => keys::window::CONTEXT_EDIT_CONNECTION,
            Self::Save => keys::window::CONTEXT_SAVE_CONNECTION,
        }
    }
}

/// The saved-connection row a card offers, only for SSH.
fn connection_action(tab: &Tab) -> Option<TabConnectionAction> {
    if tab.tab_type != TabType::Ssh {
        return None;
    }
    let label = tab_connection_action_label(tab)?;
    if label == keys::window::CONTEXT_EDIT_CONNECTION.as_str() {
        Some(TabConnectionAction::Edit)
    } else if label == keys::window::CONTEXT_SAVE_CONNECTION.as_str() {
        Some(TabConnectionAction::Save)
    } else {
        None
    }
}

/// Which tabs a close row removes, relative to the clicked one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseRange {
    Others,
    Left,
    Right,
}

/// The one tab context menu a window can show.
pub(in crate::app::window) struct TabContextMenu {
    menu: Option<Entity<ContextMenu>>,
}

impl TabContextMenu {
    /// Creates a window with no tab menu open.
    pub(in crate::app::window) fn new() -> Self {
        Self { menu: None }
    }

    /// Replaces the palette, including one menu that is already open.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut App) {
        if let Some(menu) = &self.menu {
            menu.update(cx, |menu, cx| menu.set_theme(theme, cx));
        }
    }

    /// Closes the open menu and restores the focus it took.
    pub(in crate::app::window) fn dismiss(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |menu, cx| menu.dismiss(window, cx));
        }
    }

    /// The menu as a window-level child, while the slot still holds one.
    pub(in crate::app::window) fn element(&self) -> Option<Entity<ContextMenu>> {
        self.menu.clone()
    }

    /// Whether a menu is on screen, as the window keys and tests read it.
    pub(in crate::app::window) fn is_open(&self, cx: &App) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|menu| menu.read(cx).is_open())
    }

    /// Closes the open menu on Escape, returning whether one was showing.
    pub(in crate::app::window) fn dismiss_escape(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.is_open(cx) {
            return false;
        }
        self.dismiss(window, cx);
        true
    }

    /// The id of the open menu; the window test names it.
    #[cfg(test)]
    pub(in crate::app::window) fn menu_id(&self, cx: &App) -> Option<SharedString> {
        self.menu.as_ref().map(|menu| menu.read(cx).id()).cloned()
    }
}

impl Prototype {
    /// Opens the strip menu for `target`, replacing one already showing.
    pub(in crate::app::window) fn open_tab_context_menu(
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
            EDIT_CONNECTION => self.open_menu_connection(target, window, cx),
            PIN_HEADER => self.pin_menu_header(target, true, cx),
            UNPIN_HEADER => self.pin_menu_header(target, false, cx),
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
            COLLAPSE_TAB => {
                if let TabMenuTarget::Session(tab) = target {
                    self.collapse_tab(tab, window, cx);
                }
            }
            CLOSE_OTHERS => self.close_menu_cards(target, CloseRange::Others, window, cx),
            CLOSE_LEFT => self.close_menu_cards(target, CloseRange::Left, window, cx),
            CLOSE_RIGHT => self.close_menu_cards(target, CloseRange::Right, window, cx),
            _ => self.run_tab_log_action(target, action, cx),
        }
    }

    /// Opens the saved-connection form for the SSH card the menu opened on.
    ///
    /// The card is read again here instead of using the state the rows were
    /// built from, so a menu left open while its tab goes away never edits the
    /// tab that happens to be active then.
    fn open_menu_connection(
        &mut self,
        target: TabMenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let TabMenuTarget::Session(tab) = target else {
            return;
        };
        let Some(saved) = self.tabs.get(tab).map(|entry| entry.saved.clone()) else {
            return;
        };
        let Some(action) = connection_action(&saved) else {
            return;
        };
        match action {
            TabConnectionAction::Edit => {
                let Some(profile_id) = saved
                    .connection
                    .as_ref()
                    .and_then(|connection| connection.profile_id.as_deref())
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned)
                else {
                    return;
                };
                self.open_saved_connections(window, cx);
                self.ui
                    .saved_connections
                    .update(cx, |saved_connections, cx| {
                        saved_connections.open_edit_profile_by_id(profile_id, window, cx);
                    });
            }
            TabConnectionAction::Save => {
                self.open_new_saved_connection(Some(draft_profile_from_tab(&saved)), window, cx)
            }
        }
    }

    /// Pins or unpins the connection header of the tab the menu opened on.
    fn pin_menu_header(&mut self, target: TabMenuTarget, pinned: bool, cx: &mut Context<Self>) {
        let TabMenuTarget::Session(tab) = target else {
            return;
        };
        set_connection_header_pinned(self, tab, pinned);
        cx.notify();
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
            self.close_menu_page_side(target, range, window, cx);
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

    /// Closes the tabs on one side of a page tab.
    ///
    /// A page tab sits after the session cards, so everything on its left is
    /// those cards plus the page tabs before it. The page tabs close only
    /// once the sessions are gone, because a close that still has to ask may
    /// be cancelled.
    fn close_menu_page_side(
        &mut self,
        target: TabMenuTarget,
        range: CloseRange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (close_tunnels, close_settings) = match (target, range) {
            (TabMenuTarget::Tunnels, CloseRange::Others | CloseRange::Right) => (false, true),
            (TabMenuTarget::Settings, CloseRange::Others | CloseRange::Left) => (true, false),
            _ => (false, false),
        };
        let cards = self.splits.card_active_ids();
        let panes = if range == CloseRange::Right {
            Vec::new()
        } else {
            cards
                .iter()
                .flat_map(|card| self.splits.card_panes(*card))
                .collect()
        };
        self.close_menu_panes(panes, window, cx);
        if self.ui.lifecycle.close.is_some() {
            return;
        }
        if close_tunnels {
            self.close_tunnel_page(window, cx);
        }
        if close_settings {
            self.close_settings(window, cx);
        }
    }

    /// Closes the panes that still exist, in the order it receives them.
    fn close_menu_panes(&mut self, panes: Vec<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if panes.is_empty() {
            return;
        }
        self.request_close_panes(CloseKind::Batch, panes, window, cx);
    }
}

/// Builds the rows for one target from the window's current state.
fn tab_actions(prototype: &Prototype, target: TabMenuTarget, cx: &App) -> Vec<MenuAction> {
    let state = match target {
        TabMenuTarget::Session(tab) => TabMenuState::new(prototype, tab),
        TabMenuTarget::Settings | TabMenuTarget::Tunnels => TabMenuState::page(prototype, target),
    };
    actions(prototype.ui.locale.read(cx), target, state)
}

/// Builds the localized rows for one menu target.
pub(in crate::app::window) fn actions(
    locale: &Locale,
    target: TabMenuTarget,
    state: TabMenuState,
) -> Vec<MenuAction> {
    match target {
        TabMenuTarget::Session(_) => rows::session_actions(locale, state),
        TabMenuTarget::Settings | TabMenuTarget::Tunnels => rows::page_actions(locale, &state),
    }
}

/// One enabled row with its optional icon and shortcut.
pub(in crate::app::window) fn row(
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

/// Reads one label in the window's language. A missing catalogue entry falls
/// back to the key name so the gap is visible instead of blank.
pub(in crate::app::window) fn label(locale: &Locale, key: TranslationKey) -> SharedString {
    locale
        .text(key)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a tab menu label: {error}");
            key.as_str().to_string()
        })
        .into()
}
