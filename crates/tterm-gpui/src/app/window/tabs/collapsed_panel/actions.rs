//! The hooks, collapse snapshots and set mutations of the collapsed-tabs
//! window flow.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::{App, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::collapsed_tabs::{
    add_collapsed_set, clear_unpinned_collapsed_sets, collapsed_set_of, remove_collapsed_group,
    remove_collapsed_set, rename_collapsed_set as rename_set_in_list,
    toggle_pin_collapsed_group as toggle_pin_group_in_list,
    toggle_pin_collapsed_set as toggle_pin_in_list,
};
use tterm_core::workspace::tab::Tab;
use tterm_ui::components::toast::ToastVariant;

use super::await_answer;
use super::storage::{ContentTarget, StorageCall};
use crate::app::window::Prototype;
use crate::collapsed_tabs::{
    ClearAllHook, CloseHook, CollapseAllHook, CollapsedTabsHooks, DeleteGroupHook, DeleteSetHook,
    RenameSetHook, RestoreGroupHook, RestoreSetHook, TogglePinGroupHook, TogglePinSetHook,
};

/// The window's answers to the panel's buttons.
///
/// Every answer is deferred: a button of the panel runs inside the panel's own
/// update, and the window then reads and updates that same panel, which may
/// not happen while its update is still on the stack.
pub(super) fn hooks_for(cx: &Context<Prototype>) -> CollapsedTabsHooks {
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
    let clearing = workspace.clone();
    let on_clear_all: ClearAllHook = Rc::new(move |window, cx| {
        let clearing = clearing.clone();
        window.defer(cx, move |_window, cx| {
            let _ = clearing.update(cx, |prototype, cx| prototype.clear_collapsed_sets(cx));
        });
    });
    let pinning = workspace.clone();
    let on_toggle_pin_set: TogglePinSetHook = Rc::new(move |set_id, window, cx| {
        let pinning = pinning.clone();
        window.defer(cx, move |_window, cx| {
            let _ = pinning.update(cx, |prototype, cx| {
                prototype.toggle_pin_collapsed_set(set_id.clone(), cx);
            });
        });
    });
    let pinning_group = workspace.clone();
    let on_toggle_pin_group: TogglePinGroupHook = Rc::new(move |set_id, group_id, window, cx| {
        let pinning = pinning_group.clone();
        window.defer(cx, move |_window, cx| {
            let _ = pinning.update(cx, |prototype, cx| {
                prototype.toggle_pin_collapsed_group(set_id.clone(), group_id.clone(), cx);
            });
        });
    });
    let renaming = workspace.clone();
    let on_rename_set: RenameSetHook = Rc::new(move |set_id, name, window, cx| {
        let renaming = renaming.clone();
        window.defer(cx, move |_window, cx| {
            let _ = renaming.update(cx, |prototype, cx| {
                prototype.rename_collapsed_set(set_id.clone(), name.clone(), cx);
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
        on_clear_all,
        on_toggle_pin_set,
        on_toggle_pin_group,
        on_rename_set,
        on_close,
    }
}

impl Prototype {
    /// Puts the card holding `pane_id` away, with every pane of it.
    pub(in crate::app::window) fn collapse_tab(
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
    pub(in crate::app::window) fn collapse_all_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(in crate::app::window) fn finalize_collapse_groups(
        &mut self,
        groups: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = self.collapsing_panes(groups);
        if panes.is_empty() {
            return;
        }
        let (mut content_keys, targets) = self.capture_collapse_content(&panes);
        let storage = self.ui.collapsed_tabs.storage.clone();
        if let Some(kept) = storage.inline_content_keys(&targets) {
            let kept = kept.into_iter().collect::<HashSet<_>>();
            content_keys.retain(|_, key| kept.contains(key));
        }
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
        // The set keeps these cards, so closing them is not recorded for
        // Reopen Closed Tab.
        self.close_tabs_batch(&panes, window, cx);
        self.save_collapsed_content(targets, cx);
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(add_collapsed_set(view.sets(), set), cx);
        });
        self.save_collapsed_sets(cx);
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
    /// The models are collected before the sessions close, because closing a
    /// tab disposes its terminal, but their ANSI is serialized by the storage worker.
    fn capture_collapse_content(
        &self,
        panes: &[usize],
    ) -> (HashMap<String, String>, Vec<ContentTarget>) {
        let mut keys = HashMap::new();
        let mut targets = Vec::new();
        for pane in panes {
            let Some(session) = self
                .tabs
                .get(*pane)
                .and_then(|tab| tab.binding.as_ref())
                .and_then(|binding| binding.session())
            else {
                continue;
            };
            let key = format!("collapsed-{}", uuid::Uuid::new_v4());
            keys.insert(pane.to_string(), key.clone());
            targets.push((key, session.model()));
        }
        (keys, targets)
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

    /// Flips whether one set is pinned and saves the reordered list.
    pub(in crate::app::window) fn toggle_pin_collapsed_set(
        &mut self,
        set_id: String,
        cx: &mut Context<Self>,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            let next = toggle_pin_in_list(view.sets(), &set_id, now);
            view.set_sets(next, cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Flips whether one group of a set is pinned and saves the change.
    pub(in crate::app::window) fn toggle_pin_collapsed_group(
        &mut self,
        set_id: String,
        group_id: String,
        cx: &mut Context<Self>,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            let next = toggle_pin_group_in_list(view.sets(), &set_id, &group_id, now);
            view.set_sets(next, cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Renames one set, or clears its name, and saves the change.
    pub(in crate::app::window) fn rename_collapsed_set(
        &mut self,
        set_id: String,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            let next = rename_set_in_list(view.sets(), &set_id, name.as_deref(), now);
            view.set_sets(next, cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Drops every unpinned set and prunes the content only they named.
    pub(in crate::app::window) fn clear_collapsed_sets(&mut self, cx: &mut Context<Self>) {
        let now = chrono::Utc::now().timestamp_millis();
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            let next = clear_unpinned_collapsed_sets(view.sets(), now);
            view.set_sets(next, cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Drops one card from the panel and prunes the content it kept.
    pub(in crate::app::window) fn delete_collapsed_group(
        &mut self,
        set_id: String,
        group_id: String,
        cx: &mut Context<Self>,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(
                remove_collapsed_group(view.sets(), &set_id, &group_id, now),
                cx,
            );
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Drops one set from the panel and prunes the content it kept.
    pub(in crate::app::window) fn delete_collapsed_set(
        &mut self,
        set_id: String,
        cx: &mut Context<Self>,
    ) {
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(remove_collapsed_set(view.sets(), &set_id), cx);
        });
        self.save_collapsed_sets(cx);
        cx.notify();
    }

    /// Writes the panel's sets, which also prunes the content they dropped.
    pub(super) fn save_collapsed_sets(&self, cx: &mut Context<Self>) {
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
    fn save_collapsed_content(&self, targets: Vec<ContentTarget>, cx: &mut Context<Self>) {
        if targets.is_empty() {
            return;
        }
        let storage = self.ui.collapsed_tabs.storage.clone();
        match storage.save_content(targets) {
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
    pub(super) fn report_collapsed_error(
        &self,
        key: TranslationKey,
        error: &str,
        cx: &mut Context<Self>,
    ) {
        let title = self.ui.locale.read(cx).text(key).unwrap_or_else(|failure| {
            eprintln!("tterm-gpui: failed to translate a collapsed-tabs message: {failure}");
            key.as_str().to_string()
        });
        self.push_toast(ToastVariant::Destructive, title, Some(error.to_owned()), cx);
    }
}
