//! The collapsed tabs in the native window: the trigger beside the tab strip,
//! the floating panel, and the flows that put cards away and open them again.
//!
//! A set is a snapshot of saved tabs, so the window builds it from the tabs it
//! shows, closes those tabs without recording them for Reopen Closed Tab, and
//! keeps what their terminals showed until the set is opened or dropped. Opening a
//! set connects every session anew at the end of the tab bar, with the old
//! content replayed above the new shell, exactly as `useCollapsedTabs.ts` does.

pub(super) mod storage;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, Window};
use tterm_core::config::AppConfig;
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::services::AppServices;
use tterm_core::session_restore::scrollback::{SavedScrollback, ScrollbackSnapshot};
use tterm_core::workspace::collapsed_tabs::{
    CollapsedGroup, CollapsedSet, add_collapsed_set, collapsed_group_layout, collapsed_set_of,
    content_keys_of, remove_collapsed_group, remove_collapsed_set,
};
use tterm_core::workspace::tab::{Tab, is_session_tab};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use super::session_workspace::legacy;
use super::tab_reopen::session_launch;
use super::{Prototype, TabLaunch};
use crate::collapsed_tabs::{
    CloseHook, CollapseAllHook, CollapsedTabsHooks, CollapsedTabsView, DeleteGroupHook,
    DeleteSetHook, RestoreGroupHook, RestoreSetHook,
};
use crate::locale::Locale;
use storage::{CollapsedTabsStorage, StorageCall};

/// The collapsed tabs of one window: the panel it paints, the storage behind
/// it, and whether the stored sets have been read.
pub(super) struct CollapsedTabsUi {
    /// The title-bar trigger and the floating panel.
    pub(super) view: Entity<CollapsedTabsView>,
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
pub(super) fn new_surfaces(
    locale: Entity<Locale>,
    theme: Theme,
    tab_icons: TabIconConfig,
    services: &Arc<AppServices>,
    can_save: bool,
    cx: &mut Context<Prototype>,
) -> CollapsedTabsUi {
    let storage = if can_save {
        CollapsedTabsStorage::persistent(&services.shared.runtime)
    } else {
        CollapsedTabsStorage::in_memory()
    };
    let hooks = hooks_for(cx);
    let view = cx.new(|cx| CollapsedTabsView::new(locale, theme, tab_icons, hooks, cx));
    CollapsedTabsUi {
        view,
        storage,
        loaded: Cell::new(false),
        synced: RefCell::new(SyncedPanel::default()),
    }
}

/// The window's answers to the panel's buttons.
///
/// Every answer is deferred: a button of the panel runs inside the panel's own
/// update, and the window then reads and updates that same panel, which may
/// not happen while its update is still on the stack.
fn hooks_for(cx: &Context<Prototype>) -> CollapsedTabsHooks {
    let workspace = cx.weak_entity();
    let collapsing = workspace.clone();
    let on_collapse_all: CollapseAllHook = Rc::new(move |window, cx| {
        let collapsing = collapsing.clone();
        window.defer(cx, move |window, cx| {
            let _ = collapsing.update(cx, |prototype, cx| prototype.collapse_all_tabs(window, cx));
        });
    });
    let restoring_group = workspace.clone();
    let on_restore_group: RestoreGroupHook = Rc::new(move |set_id, group, window, cx| {
        let restoring = restoring_group.clone();
        window.defer(cx, move |window, cx| {
            let _ = restoring.update(cx, |prototype, cx| {
                prototype.restore_collapsed_group(set_id.clone(), group.clone(), window, cx);
            });
        });
    });
    let restoring_set = workspace.clone();
    let on_restore_set: RestoreSetHook = Rc::new(move |set, window, cx| {
        let restoring = restoring_set.clone();
        window.defer(cx, move |window, cx| {
            let _ = restoring.update(cx, |prototype, cx| {
                prototype.restore_collapsed_set(set.clone(), window, cx);
            });
        });
    });
    let deleting_group = workspace.clone();
    let on_delete_group: DeleteGroupHook = Rc::new(move |set_id, group_id, window, cx| {
        let deleting = deleting_group.clone();
        window.defer(cx, move |_window, cx| {
            let _ = deleting.update(cx, |prototype, cx| {
                prototype.delete_collapsed_group(set_id.clone(), group_id.clone(), cx);
            });
        });
    });
    let deleting_set = workspace.clone();
    let on_delete_set: DeleteSetHook = Rc::new(move |set_id, window, cx| {
        let deleting = deleting_set.clone();
        window.defer(cx, move |_window, cx| {
            let _ = deleting.update(cx, |prototype, cx| {
                prototype.delete_collapsed_set(set_id.clone(), cx);
            });
        });
    });
    let closing = workspace;
    let on_close: Option<CloseHook> = Some(Rc::new(move |window, cx| {
        let closing = closing.clone();
        window.defer(cx, move |window, cx| {
            let _ = closing.update(cx, |prototype, cx| prototype.focus_active_pane(window, cx));
        });
    }));
    CollapsedTabsHooks {
        on_collapse_all,
        on_restore_group,
        on_restore_set,
        on_delete_group,
        on_delete_set,
        on_close,
    }
}

impl Prototype {
    /// The trigger among the title-bar's right tools, directly above the
    /// right-anchored panel it opens.
    pub(super) fn collapsed_tabs_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.trigger_element(cx))
    }

    /// The floating panel, while it is open.
    pub(super) fn collapsed_tabs_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.overlay_element(window, cx))
    }

    /// Closes the panel, as Escape does. Returns whether it was open, so the
    /// key can reach the terminal when it was not.
    pub(super) fn dismiss_collapsed_tabs_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.ui.collapsed_tabs.view.read(cx).is_open() {
            return false;
        }
        self.ui
            .collapsed_tabs
            .view
            .update(cx, |view, cx| view.close(window, cx));
        true
    }

    /// Keeps the panel's palette, icon settings and Collapse All state in step
    /// with the window. Nothing reaches the panel while it already agrees, so
    /// a frame that changed none of them costs a few comparisons.
    pub(super) fn sync_collapsed_tabs(&self, cx: &mut Context<Self>) {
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
    pub(super) fn start_collapsed_load(&mut self, cx: &mut Context<Self>) {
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

    /// Puts the card holding `pane_id` away, with every pane of it.
    pub(super) fn collapse_tab(
        &mut self,
        pane_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.splits.group_for(pane_id) else {
            return;
        };
        let groups = vec![group.id.clone()];
        self.request_collapse_groups(groups, window, cx);
    }

    /// Puts every card holding a session away as one set.
    pub(super) fn collapse_all_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let groups = self
            .splits
            .groups()
            .iter()
            .map(|group| group.id.clone())
            .collect::<Vec<_>>();
        if groups.is_empty() {
            return;
        }
        self.request_collapse_groups(groups, window, cx);
    }

    /// Puts the cards `groups` away as one set, once the questions pass.
    ///
    /// The set keeps the split it takes, so this is the place that opens a
    /// fresh tab when the last one goes: the window never holds an empty tab
    /// collection.
    pub(super) fn finalize_collapse_groups(
        &mut self,
        groups: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = self.collapsing_panes(groups);
        if panes.is_empty() {
            return;
        }
        let (content_keys, snapshots) = self.capture_collapse_content(&panes);
        let tabs = self.collapse_snapshot_tabs(cx);
        let now = chrono::Utc::now().timestamp_millis();
        let Some(set) = collapsed_set_of(
            &tabs,
            self.splits.groups(),
            groups,
            now,
            || uuid::Uuid::new_v4().to_string(),
            |pane| content_keys.get(pane).cloned(),
        ) else {
            return;
        };
        // The window's tab collection must never be empty, so a fresh default
        // shell opens before the last card it is replacing goes away.
        if panes.len() >= self.tabs.len() {
            self.new_tab(window, cx);
        }
        for pane in &panes {
            if self.tabs.get(*pane).is_some() {
                // The set keeps this card, so the closing is not recorded for
                // Reopen Closed Tab.
                self.close_tab(*pane, window, cx);
            }
        }
        self.save_collapsed_content(snapshots, cx);
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(add_collapsed_set(view.sets(), set), cx);
        });
        self.save_collapsed_sets(cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Every pane of the cards whose ids are `groups`, in strip order.
    fn collapsing_panes(&self, groups: &[String]) -> Vec<usize> {
        self.splits
            .groups()
            .iter()
            .filter(|group| groups.contains(&group.id))
            .flat_map(|group| tterm_core::workspace::tab_groups::get_pane_ids(&group.root))
            .filter_map(|id| id.parse().ok())
            .collect()
    }

    /// Keeps what the panes being put away showed, each under a new key.
    ///
    /// The content is read before the sessions close, because closing a tab
    /// disposes its terminal. A term that showed nothing gets no key, so
    /// reopening it starts without a restore banner.
    fn capture_collapse_content(
        &self,
        panes: &[usize],
    ) -> (HashMap<String, String>, Vec<ScrollbackSnapshot>) {
        let mut by_binding = HashMap::new();
        let mut keys = HashMap::new();
        for pane in panes {
            let Some(binding) = self
                .tabs
                .get(*pane)
                .and_then(|tab| tab.binding.as_ref())
                .filter(|binding| binding.session().is_some())
            else {
                continue;
            };
            let key = format!("collapsed-{}", uuid::Uuid::new_v4());
            by_binding.insert(binding.tab_id().to_owned(), key.clone());
            keys.insert(pane.to_string(), key);
        }
        let mut snapshots = self.scrollback_snapshots_for(&by_binding);
        snapshots.retain(|snapshot| !snapshot.content.trim().is_empty());
        let kept = snapshots
            .iter()
            .map(|snapshot| snapshot.tab_id.as_str())
            .collect::<HashSet<_>>();
        keys.retain(|_, key| kept.contains(key.as_str()));
        (keys, snapshots)
    }

    /// The saved tabs the collapse snapshot reads.
    ///
    /// Each pane is named by the window's own key, the title is the one the
    /// strip shows, and an agent session travels only when resuming them is
    /// on. The secrets themselves are dropped by the core's snapshot.
    fn collapse_snapshot_tabs(&self, cx: &App) -> Vec<Tab> {
        let resume = self.factory.config.read(cx).config().resume_agent_sessions;
        let locale = self.ui.locale.read(cx);
        self.tabs
            .ordered()
            .map(|(id, tab)| {
                let mut saved = tab.saved().clone();
                saved.set_id(id.to_string());
                saved.set_title(tab.display_title(locale));
                if resume
                    && tab.may_resume_agent()
                    && let Some(connection) = saved.connection.clone()
                {
                    let mut connection = connection;
                    let agent = tab
                        .agent_resume()
                        .and_then(|resume| serde_json::to_value(resume).ok());
                    connection.set_agent_resume(agent);
                    saved.set_connection(Some(connection));
                }
                saved
            })
            .collect()
    }

    /// Opens one card of a set again, at the end of the bar.
    pub(super) fn restore_collapsed_group(
        &mut self,
        set_id: String,
        group: CollapsedGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = content_keys_of(std::slice::from_ref(&group));
        self.forget_collapsed_group(&set_id, &group.id, cx);
        self.take_collapsed_content(keys, vec![group], window, cx);
    }

    /// Opens every card of a set again, at the end of the bar.
    pub(super) fn restore_collapsed_set(
        &mut self,
        set: CollapsedSet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = content_keys_of(&set.groups);
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(remove_collapsed_set(view.sets(), &set.id), cx);
        });
        self.take_collapsed_content(keys, set.groups, window, cx);
    }

    /// Takes one card out of the panel without touching its content.
    fn forget_collapsed_group(&mut self, set_id: &str, group_id: &str, cx: &mut Context<Self>) {
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(remove_collapsed_group(view.sets(), set_id, group_id), cx);
        });
    }

    /// Reads the content of the cards being opened before the sets are saved.
    ///
    /// The save that follows prunes every key the sets no longer name, so the
    /// queue has to see the read first. Both answers then reopen the cards on
    /// the UI thread, which is where the window's tabs live.
    fn take_collapsed_content(
        &mut self,
        keys: Vec<String>,
        groups: Vec<CollapsedGroup>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let storage = self.ui.collapsed_tabs.storage.clone();
        match storage.take_content(keys) {
            StorageCall::Ready(result) => {
                self.save_collapsed_sets(cx);
                self.reopen_collapsed_content(groups, result, window, cx);
            }
            StorageCall::Pending(receiver) => {
                let workspace = cx.weak_entity();
                cx.spawn_in(window, async move |_, cx| {
                    let result = await_answer(receiver).await;
                    let _ = cx.update(|window, cx| {
                        let _ = workspace.update(cx, |prototype, cx| {
                            prototype.save_collapsed_sets(cx);
                            prototype.reopen_collapsed_content(groups, result, window, cx);
                        });
                    });
                })
                .detach();
            }
        }
    }

    /// Opens the cards of a set once their content arrived.
    ///
    /// A failed read only costs the old content: the tabs still open, as the
    /// WebView's silent content read does.
    fn reopen_collapsed_content(
        &mut self,
        groups: Vec<CollapsedGroup>,
        result: Result<Vec<SavedScrollback>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = match result {
            Ok(saved) => saved,
            Err(error) => {
                self.report_collapsed_error(keys::collapsed_tabs::LOAD_FAILED, &error, cx);
                Vec::new()
            }
        };
        self.reopen_collapsed_groups(groups, saved, window, cx);
    }

    /// Opens the groups at the end of the bar and focuses the first one.
    ///
    /// Returns whether anything opened, so a group without a session leaves
    /// the window as it was.
    fn reopen_collapsed_groups(
        &mut self,
        groups: Vec<CollapsedGroup>,
        saved: Vec<SavedScrollback>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut content = saved
            .into_iter()
            .map(|snapshot| (snapshot.tab_id.clone(), snapshot))
            .collect::<HashMap<_, _>>();
        let config = self.factory.config.read(cx).config().clone();
        let resume = config.resume_agent_sessions;
        let locale = self.ui.locale.clone();
        let previous = self.leave_overlay_pages(cx);
        let mut focus = None;
        for group in &groups {
            let launches =
                self.collapsed_launches(group, &mut content, &config, &locale, resume, cx);
            if launches.is_empty() {
                continue;
            }
            let mut ids = Vec::with_capacity(launches.len());
            for launch in launches {
                self.tabs
                    .push(|id| self.factory.open_launch(id, launch, &locale, cx));
                ids.push(self.tabs.active_id());
            }
            self.splits
                .place_reopened(&collapsed_group_layout(group), &ids);
            // A pane whose anchor is gone gets a card of its own.
            for id in &ids {
                self.splits.open(*id);
            }
            if focus.is_none() {
                focus = ids
                    .get(group.active_index)
                    .copied()
                    .or_else(|| ids.first().copied());
            }
        }
        let Some(focus) = focus else {
            return false;
        };
        self.refresh_local_titles(cx);
        self.sync_tab_order();
        self.tabs.select(focus);
        self.splits.focus(self.tabs.active_id());
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
        true
    }

    /// The launches one collapsed card opens again, one pane at a time.
    ///
    /// Each content key is taken out of `content` as it is read, because the
    /// keys are unique and a reopened term owns its copy.
    fn collapsed_launches(
        &mut self,
        group: &CollapsedGroup,
        content: &mut HashMap<String, SavedScrollback>,
        config: &AppConfig,
        locale: &Entity<Locale>,
        resume: bool,
        cx: &App,
    ) -> Vec<TabLaunch> {
        let mut launches = Vec::with_capacity(group.tabs.len());
        for (index, closed) in group.tabs.iter().enumerate() {
            let Some(mut saved) = closed.to_tab() else {
                continue;
            };
            let saved_id = self.next_saved_id();
            saved.set_id(saved_id);
            saved.set_is_active(false);
            if !resume {
                clear_agent_resume(&mut saved);
            }
            let restored = group
                .content_keys
                .get(index)
                .and_then(|key| key.as_ref())
                .and_then(|key| content.remove(key))
                .and_then(|snapshot| legacy::restored_history(locale.read(cx), snapshot));
            launches.push(session_launch(saved, true, config).with_restored_history(restored));
        }
        launches
    }

    /// Drops one card from the panel and prunes the content it kept.
    pub(super) fn delete_collapsed_group(
        &mut self,
        set_id: String,
        group_id: String,
        cx: &mut Context<Self>,
    ) {
        self.forget_collapsed_group(&set_id, &group_id, cx);
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Drops one set from the panel and prunes the content it kept.
    pub(super) fn delete_collapsed_set(&mut self, set_id: String, cx: &mut Context<Self>) {
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(remove_collapsed_set(view.sets(), &set_id), cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Writes the panel's sets, which also prunes the content they dropped.
    fn save_collapsed_sets(&self, cx: &mut Context<Self>) {
        if !self.ui.collapsed_tabs.loaded.get() {
            return;
        }
        let sets = self.ui.collapsed_tabs.view.read(cx).sets().to_vec();
        let storage = self.ui.collapsed_tabs.storage.clone();
        match storage.save_sets(sets) {
            StorageCall::Ready(result) => self.finish_collapsed_save(result, cx),
            StorageCall::Pending(receiver) => {
                let workspace = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    let result = await_answer(receiver).await;
                    let _ = workspace.update(cx, |prototype, cx| {
                        prototype.finish_collapsed_save(result, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Reports a failed save, which leaves the panel as it is on screen.
    fn finish_collapsed_save(&self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            self.report_collapsed_error(keys::collapsed_tabs::SAVE_FAILED, &error, cx);
        }
    }

    /// Keeps what the collapsed terminals showed.
    fn save_collapsed_content(&self, snapshots: Vec<ScrollbackSnapshot>, cx: &mut Context<Self>) {
        if snapshots.is_empty() {
            return;
        }
        let storage = self.ui.collapsed_tabs.storage.clone();
        match storage.save_content(snapshots) {
            StorageCall::Ready(result) => self.finish_collapsed_save(result, cx),
            StorageCall::Pending(receiver) => {
                let workspace = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    let result = await_answer(receiver).await;
                    let _ = workspace.update(cx, |prototype, cx| {
                        prototype.finish_collapsed_save(result, cx);
                    });
                })
                .detach();
            }
        }
    }

    /// Shows why the collapsed tabs could not be read or written.
    fn report_collapsed_error(&self, key: TranslationKey, error: &str, cx: &mut Context<Self>) {
        let title = self.ui.locale.read(cx).text(key).unwrap_or_else(|failure| {
            eprintln!("tterm-gpui: failed to translate a collapsed-tabs message: {failure}");
            key.as_str().to_string()
        });
        self.push_toast(ToastVariant::Destructive, title, Some(error.to_owned()), cx);
    }
}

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
    pub(super) fn collapsed_stored_content_keys(&self) -> Vec<String> {
        self.ui.collapsed_tabs.storage.stored_content_keys()
    }
}
