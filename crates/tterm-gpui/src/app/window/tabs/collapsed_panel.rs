//! The collapsed tabs in the native window: the trigger beside the tab strip,
//! the floating panel, and the flows that put cards away and open them again.
//!
//! A set is a snapshot of saved tabs, so the window builds it from the tabs it
//! shows, closes those tabs without recording them for Reopen Closed Tab, and
//! keeps what their terminals showed until the set is opened or dropped. Opening a
//! set connects every session anew at the end of the tab bar, with the old
//! content replayed above the new shell, exactly as `useCollapsedTabs.ts` does.

pub(in crate::app::window) mod storage;

mod actions;
mod fallback;
mod restore;

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, KeyDownEvent, Window};
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::services::AppServices;
use tterm_core::workspace::collapsed_tabs::CollapsedSet;
use tterm_core::workspace::tab::{Tab, is_session_tab};
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::collapsed_tabs::CollapsedTabsView;
use crate::locale::Locale;
use storage::CollapsedTabsStorage;

/// The collapsed tabs of one window: the panel it paints, the storage behind
/// it, and whether the stored sets have been read.
pub(in crate::app::window) struct CollapsedTabsUi {
    /// The title-bar trigger and the floating panel.
    pub(in crate::app::window) view: Entity<CollapsedTabsView>,
    /// The queue the sets and their content are read and written through.
    storage: CollapsedTabsStorage,
    /// Whether the stored sets were read. Saving before that would replace
    /// them with this window's list, so a set collapsed earlier stays here.
    loaded: Cell<bool>,
    /// What the panel was last told, so a frame that changed nothing leaves
    /// it untouched.
    synced: RefCell<SyncedPanel>,
}

/// The window facts the panel mirrors.
#[derive(Default)]
struct SyncedPanel {
    can_collapse: Option<bool>,
    theme: Option<Theme>,
    tab_icons: Option<TabIconConfig>,
}

impl SyncedPanel {
    /// Whether the panel already shows every one of these facts.
    fn matches(&self, can_collapse: bool, theme: Theme, tab_icons: &TabIconConfig) -> bool {
        self.can_collapse == Some(can_collapse)
            && self.theme == Some(theme)
            && self.tab_icons.as_ref() == Some(tab_icons)
    }
}

/// Builds the collapsed-tabs panel and the queue behind it.
///
/// `can_save` is the workspace's answer, not a test flag: a window whose
/// workspace has nowhere to be written keeps its collapsed sets in memory
/// rather than writing a database it could not restore from. That is also why
/// every window test runs on the in-memory storage.
pub(in crate::app::window) fn new_surfaces(
    locale: Entity<Locale>,
    theme: Theme,
    tab_icons: TabIconConfig,
    services: &Arc<AppServices>,
    can_save: bool,
    cx: &mut Context<Prototype>,
) -> CollapsedTabsUi {
    // A window whose database is not open yet, as in a test with workspace
    // saving on, keeps its sets in memory rather than reporting a load error.
    let storage = if can_save && tterm_core::db::get().is_ok() {
        CollapsedTabsStorage::persistent(&services.shared.runtime)
    } else {
        CollapsedTabsStorage::in_memory()
    };
    let hooks = actions::hooks_for(cx);
    let view = cx.new(|cx| CollapsedTabsView::new(locale, theme, tab_icons, hooks, cx));
    CollapsedTabsUi {
        view,
        storage,
        loaded: Cell::new(false),
        synced: RefCell::new(SyncedPanel::default()),
    }
}

impl Prototype {
    /// The trigger among the title-bar's right tools, directly above the
    /// right-anchored panel it opens.
    pub(in crate::app::window) fn collapsed_tabs_trigger(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = self
            .ui
            .locale
            .read(cx)
            .text(keys::collapsed_tabs::TITLE)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a collapsed-tabs label: {error}");
                keys::collapsed_tabs::TITLE.as_str().to_owned()
            });
        let hint = self.shortcut_hint(&label, KeymapActionId::CollapsedTabsToggle);
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.trigger_element_with_label(hint, cx))
    }

    /// The floating panel, while it is open.
    pub(in crate::app::window) fn collapsed_tabs_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.overlay_element(window, cx))
    }

    /// Closes the panel, as Escape does. Returns whether the key was handled,
    /// so the key can reach the terminal when it was not.
    pub(in crate::app::window) fn dismiss_collapsed_tabs_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ui.collapsed_tabs.view.read(cx).is_open() {
            return false;
        }
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.handle_escape(window, cx);
        });
        true
    }

    /// Whether the panel has an inline rename field open.
    pub(in crate::app::window) fn collapsed_tabs_renaming(&self, cx: &App) -> bool {
        self.ui.collapsed_tabs.view.read(cx).is_renaming()
    }

    /// Whether the panel has its inline search field open.
    pub(in crate::app::window) fn collapsed_tabs_searching(&self, cx: &App) -> bool {
        self.ui.collapsed_tabs.view.read(cx).is_searching()
    }

    /// Offers one key to the open collapsed-tabs panel.
    pub(in crate::app::window) fn handle_collapsed_tabs_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.handle_key_down(event, window, cx);
        });
    }

    /// Keeps the panel's palette, icon settings and Collapse All state in step
    /// with the window. Nothing reaches the panel while it already agrees, so
    /// a frame that changed none of them costs a few comparisons.
    pub(in crate::app::window) fn sync_collapsed_tabs(&self, cx: &mut Context<Self>) {
        // Every card of the strip holds a session tab, so the window can put
        // one away exactly while it holds a session tab at all.
        let can_collapse = self
            .tabs
            .ordered()
            .any(|(_, tab)| is_session_tab(tab.saved()));
        let theme = self.ui.theme;
        let mut synced = self.ui.collapsed_tabs.synced.borrow_mut();
        let tab_icons = {
            let configured = self.factory.config.read(cx).config();
            if synced.matches(can_collapse, theme, &configured.tab_icons) {
                return;
            }
            configured.tab_icons.clone()
        };
        *synced = SyncedPanel {
            can_collapse: Some(can_collapse),
            theme: Some(theme),
            tab_icons: Some(tab_icons.clone()),
        };
        drop(synced);
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_can_collapse(can_collapse, cx);
            view.set_theme(theme, cx);
            view.set_tab_icons(tab_icons, cx);
        });
    }

    /// Reads the stored sets once the window exists.
    pub(in crate::app::window) fn start_collapsed_load(&mut self, cx: &mut Context<Self>) {
        match self.ui.collapsed_tabs.storage.load() {
            StorageCall::Ready(result) => self.apply_collapsed_load(result, cx),
            StorageCall::Pending(receiver) => {
                cx.spawn(async move |prototype, cx| {
                    let result = await_answer(receiver).await;
                    let _ = prototype.update(cx, |prototype, cx| {
                        prototype.apply_collapsed_load(result, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Reloads the stored sets after a sync wrote collapsed tabs locally.
    pub(in crate::app::window) fn reload_collapsed_tabs(&mut self, cx: &mut Context<Self>) {
        match self.ui.collapsed_tabs.storage.load() {
            StorageCall::Ready(result) => self.apply_collapsed_reload(result, cx),
            StorageCall::Pending(receiver) => {
                cx.spawn(async move |prototype, cx| {
                    let result = await_answer(receiver).await;
                    let _ = prototype.update(cx, |prototype, cx| {
                        prototype.apply_collapsed_reload(result, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Replaces the panel's sets with the stored ones, unlike the initial load
    /// that keeps sets collapsed while storage was loading.
    pub(in crate::app::window) fn apply_collapsed_reload(
        &mut self,
        result: Result<Vec<CollapsedSet>, String>,
        cx: &mut Context<Self>,
    ) {
        let sets = match result {
            Ok(sets) => sets,
            Err(error) => {
                self.report_collapsed_error(keys::collapsed_tabs::LOAD_FAILED, &error, cx);
                return;
            }
        };
        self.ui.collapsed_tabs.loaded.set(true);
        let view = self.ui.collapsed_tabs.view.clone();
        view.update(cx, |view, cx| view.set_sets(sets, cx));
        cx.notify();
    }

    /// Lists the stored sets after the ones this window already holds.
    fn apply_collapsed_load(
        &mut self,
        result: Result<Vec<CollapsedSet>, String>,
        cx: &mut Context<Self>,
    ) {
        let sets = match result {
            Ok(sets) => sets,
            Err(error) => {
                self.report_collapsed_error(keys::collapsed_tabs::LOAD_FAILED, &error, cx);
                return;
            }
        };
        self.ui.collapsed_tabs.loaded.set(true);
        let view = self.ui.collapsed_tabs.view.clone();
        view.update(cx, |view, cx| {
            // A set collapsed while the stored ones loaded comes first, as the
            // WebView merges them.
            let mut merged = view.sets().to_vec();
            merged.extend(sets);
            view.set_sets(merged, cx);
        });
    }
}

use storage::StorageCall;

/// Awaits one queued answer, reporting a queue that stopped as an error.
async fn await_answer<T>(
    receiver: tokio::sync::oneshot::Receiver<Result<T, String>>,
) -> Result<T, String> {
    receiver
        .await
        .unwrap_or_else(|_| Err("The collapsed-tabs storage stopped before it answered.".into()))
}

/// Drops the agent session from a reopened tab when resuming them is off.
fn clear_agent_resume(tab: &mut Tab) {
    let Some(mut connection) = tab.connection.clone() else {
        return;
    };
    connection.set_agent_resume(None);
    tab.set_connection(Some(connection));
}

#[cfg(test)]
impl Prototype {
    /// The content keys the in-memory storage still holds, for the window
    /// tests that check what a delete pruned.
    pub(in crate::app::window) fn collapsed_stored_content_keys(&self) -> Vec<String> {
        self.ui.collapsed_tabs.storage.stored_content_keys()
    }

    /// The sets the in-memory storage holds, for the window tests that check
    /// what a mutation persisted.
    pub(in crate::app::window) fn collapsed_stored_sets(&self) -> Vec<CollapsedSet> {
        self.ui.collapsed_tabs.storage.stored_sets()
    }
}
