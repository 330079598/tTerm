//! Restoring collapsed sets and groups, including the non-destructive path a
//! pinned set keeps its scrollback for another restore.

use std::collections::HashMap;

use gpui_kit::{App, Context, Entity, Window};
use tterm_core::config::AppConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::session_restore::scrollback::SavedScrollback;
use tterm_core::workspace::collapsed_tabs::{
    CollapsedGroup, CollapsedSet, collapsed_group_layout, content_keys_of, remove_collapsed_group,
    remove_collapsed_groups, remove_collapsed_set,
};
use tterm_core::workspace::tab::TabType;
use tterm_ui::components::toast::ToastVariant;

use super::fallback;
use super::storage::StorageCall;
use super::{await_answer, clear_agent_resume};
use crate::app::window::session::session_workspace::legacy;
use crate::app::window::tabs::tab_reopen::session_launch;
use crate::app::window::{Prototype, TabLaunch};
use crate::locale::Locale;

impl Prototype {
    /// Opens one card of a set again, at the end of the bar.
    ///
    /// A group of a pinned set stays in the panel and keeps its content for
    /// another restore; an unpinned group leaves and its content is taken.
    pub(in crate::app::window) fn restore_collapsed_group(
        &mut self,
        set_id: String,
        group: CollapsedGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pinned = self
            .ui
            .collapsed_tabs
            .view
            .read(cx)
            .sets()
            .iter()
            .find(|set| set.id == set_id)
            .map_or(group.pinned, |set| {
                if set.pinned {
                    return true;
                }
                set.groups
                    .iter()
                    .find(|candidate| candidate.id == group.id)
                    .map_or(group.pinned, |stored| stored.pinned)
            });
        let keys = content_keys_of(std::slice::from_ref(&group));
        if !pinned {
            self.ui.collapsed_tabs.view.update(cx, |view, cx| {
                let now = chrono::Utc::now().timestamp_millis();
                view.set_sets(
                    remove_collapsed_group(view.sets(), &set_id, &group.id, now),
                    cx,
                );
            });
        }
        self.read_collapsed_content(keys, vec![group], pinned, !pinned, window, cx);
    }

    /// Opens every card of a set again, at the end of the bar.
    ///
    /// A pinned set stays listed whole; in an unpinned set only unpinned
    /// groups leave the list, while pinned groups stay for another restore.
    pub(in crate::app::window) fn restore_collapsed_set(
        &mut self,
        set: CollapsedSet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stored = self
            .ui
            .collapsed_tabs
            .view
            .read(cx)
            .sets()
            .iter()
            .find(|candidate| candidate.id == set.id)
            .cloned()
            .unwrap_or_else(|| set.clone());
        let keys = content_keys_of(&set.groups);
        if stored.pinned {
            self.read_collapsed_content(keys, set.groups, true, false, window, cx);
            return;
        }
        let unpinned_ids = set
            .groups
            .iter()
            .filter(|group| {
                let group_pinned = group.pinned
                    || stored
                        .groups
                        .iter()
                        .find(|candidate| candidate.id == group.id)
                        .is_some_and(|candidate| candidate.pinned);
                !group_pinned
            })
            .map(|group| group.id.clone())
            .collect::<Vec<_>>();
        if unpinned_ids.is_empty() {
            self.read_collapsed_content(keys, set.groups, true, false, window, cx);
            return;
        }
        let stored_empties = stored
            .groups
            .iter()
            .all(|group| unpinned_ids.contains(&group.id));
        if stored_empties {
            self.ui.collapsed_tabs.view.update(cx, |view, cx| {
                view.set_sets(remove_collapsed_set(view.sets(), &set.id), cx);
            });
            self.read_collapsed_content(keys, set.groups, false, true, window, cx);
            return;
        }
        self.ui.collapsed_tabs.view.update(cx, |view, cx| {
            view.set_sets(
                remove_collapsed_groups(
                    view.sets(),
                    &set.id,
                    &unpinned_ids,
                    chrono::Utc::now().timestamp_millis(),
                ),
                cx,
            );
        });
        self.read_collapsed_content(keys, set.groups, true, true, window, cx);
    }

    /// Reads the content of the cards being opened before the sets are saved.
    ///
    /// A pinned restore peeks so the files and in-memory entries stay for the
    /// next restore. An unpinned restore takes and saves first, because the
    /// save prunes every key the sets no longer name. Both answers then reopen
    /// the cards on the UI thread, which is where the window's tabs live.
    fn read_collapsed_content(
        &mut self,
        keys: Vec<String>,
        groups: Vec<CollapsedGroup>,
        keep_content: bool,
        save_sets: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let storage = self.ui.collapsed_tabs.storage.clone();
        let call = if keep_content {
            storage.peek_content(keys)
        } else {
            storage.take_content(keys)
        };
        match call {
            StorageCall::Ready(result) => {
                if save_sets {
                    self.save_collapsed_sets(cx);
                }
                self.reopen_collapsed_content(groups, result, window, cx);
            }
            StorageCall::Pending(receiver) => {
                let workspace = cx.weak_entity();
                cx.spawn_in(window, async move |_, cx| {
                    let result = await_answer(receiver).await;
                    let _ = cx.update(|window, cx| {
                        let _ = workspace.update(cx, |prototype, cx| {
                            if save_sets {
                                prototype.save_collapsed_sets(cx);
                            }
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
        let mut reopened = 0usize;
        let mut fallback_count = 0usize;
        for group in &groups {
            let (launches, fallbacks) =
                self.collapsed_launches(group, &mut content, &config, &locale, resume, cx);
            if launches.is_empty() {
                continue;
            }
            reopened += launches.len();
            fallback_count += fallbacks;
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
        if fallback_count > 0 {
            self.announce_collapsed_fallback(fallback_count, reopened, &locale, cx);
        }
        self.mark_workspace_dirty(cx);
        cx.notify();
        true
    }

    /// Pushes the one summary toast for a restore that degraded local panes.
    fn announce_collapsed_fallback(
        &self,
        count: usize,
        total: usize,
        locale: &Entity<Locale>,
        cx: &mut Context<Self>,
    ) {
        let title = locale
            .read(cx)
            .text(keys::collapsed_tabs::FALLBACK_TOAST_TITLE)
            .unwrap_or_else(|error| {
                eprintln!(
                    "tterm-gpui: failed to translate the collapsed-tabs fallback toast: {error}"
                );
                keys::collapsed_tabs::FALLBACK_TOAST_TITLE
                    .as_str()
                    .to_string()
            });
        let fallback_text = count.to_string();
        let arguments = [("fallback", ArgumentValue::Text(fallback_text.as_str()))];
        let request = TranslationRequest::new(keys::collapsed_tabs::FALLBACK_TOAST_SUMMARY)
            .count(total as f64)
            .arguments(&arguments);
        let summary = locale.read(cx).translate(request).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the collapsed-tabs fallback toast: {error}");
            keys::collapsed_tabs::FALLBACK_TOAST_SUMMARY
                .as_str()
                .to_string()
        });
        self.push_toast(ToastVariant::Default, title, Some(summary), cx);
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
    ) -> (Vec<TabLaunch>, usize) {
        let mut launches = Vec::with_capacity(group.tabs.len());
        let mut fallbacks = 0usize;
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
            let (launch, fell_back) = if saved.tab_type == TabType::Terminal {
                fallback::restored_local_launch(saved, config, locale.read(cx))
            } else {
                (session_launch(saved, true, config), false)
            };
            if fell_back {
                fallbacks += 1;
            }
            launches.push(launch.with_restored_history(restored));
        }
        (launches, fallbacks)
    }
}
