//! Workspace restore and persistence for the native window.
//!
//! Saved tabs keep their string ids and canonical fields. The window uses
//! independent numeric keys for its own collections, so this module is the
//! single boundary that translates between the two.

pub(in crate::app::window) mod launch;
// The collapsed tabs reopen with the same restore banner a workspace
// restore shows, so the reader is shared with the window.
pub(in crate::app::window) mod legacy;
pub(in crate::app::window) mod restore;
pub(in crate::app::window) mod save;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use gpui_kit::{App, Context, WeakEntity, Window};
use save::WorkspacePersistence;
use tokio::runtime::Handle;
use tterm_core::agents::status::AgentResumeSession;
use tterm_core::session_restore::scrollback::{
    SavedScrollback, ScrollbackSnapshot, save_scrollback_snapshots_service,
};
use tterm_core::session_restore::workspace::{
    WorkspaceLoad, WorkspaceSnapshot, load_workspace_service, save_workspace_service,
};

use super::super::{Prototype, WindowTab};

/// The final workspace write used by the close gate.
pub(in crate::app::window) type WorkspaceFuture =
    Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;

/// Loads the saved workspace before the GPUI event loop starts.
pub(in crate::app::window) fn load_startup(runtime: &Handle) -> WorkspaceLoad {
    match runtime.block_on(load_workspace_service()) {
        Ok(load) => load,
        Err(error) => {
            eprintln!("tterm-gpui: failed to load the workspace: {error}");
            WorkspaceLoad::Unreadable { reason: error }
        }
    }
}

/// A loaded workspace can only be written when decoding lost nothing.
pub(in crate::app::window) fn can_save(load: &WorkspaceLoad) -> bool {
    match load {
        WorkspaceLoad::Empty => true,
        WorkspaceLoad::Readable { can_save, .. } => *can_save,
        WorkspaceLoad::Unreadable { .. } | WorkspaceLoad::Future { .. } => false,
    }
}

/// The tabs and groups a readable workspace restored, if any.
pub(in crate::app::window) fn snapshot(load: WorkspaceLoad) -> Option<WorkspaceSnapshot> {
    match load {
        WorkspaceLoad::Readable { snapshot, .. } => Some(snapshot),
        _ => None,
    }
}

/// The shared final write for the quit fallback.
pub(in crate::app::window) fn shared_slot() -> Arc<Mutex<Option<save::WorkspaceSave>>> {
    Arc::new(Mutex::new(None))
}

fn write_global(snapshot: WorkspaceSnapshot) -> WorkspaceFuture {
    Box::pin(save_workspace_service(snapshot))
}

fn write_scrollback_global(snapshots: Vec<ScrollbackSnapshot>) -> WorkspaceFuture {
    Box::pin(save_scrollback_snapshots_service(snapshots))
}

/// The workspace state loaded before the window is built.
pub(in crate::app::window) struct StartupWorkspace {
    pub load: WorkspaceLoad,
    pub persistence: WorkspacePersistence,
    pub restore: bool,
    /// The Tauri-era snapshots to replay, keyed by the tab they belong to.
    pub legacy: HashMap<String, SavedScrollback>,
    /// Whether a restored SSH tab waits for saved passwords to unlock before
    /// it connects. Production startup defers them; a test may open one now.
    pub defer_ssh: bool,
}

impl StartupWorkspace {
    /// Whether this window may write the workspace it was loaded from.
    ///
    /// A window that may not write it keeps surfaces that outlive the tabs,
    /// such as the collapsed ones, in memory for the same reason.
    pub(in crate::app::window) fn can_save(&self) -> bool {
        self.persistence.can_save()
    }
}

/// Loads the saved workspace for a bare launch, or disables persistence for
/// an explicit `--ssh`/`--exec` run.
pub(in crate::app::window) fn startup(
    runtime: &Handle,
    restore: bool,
    restore_terminal_content: bool,
) -> StartupWorkspace {
    if !restore {
        return StartupWorkspace {
            load: WorkspaceLoad::Empty,
            persistence: WorkspacePersistence::start(runtime, false),
            restore: false,
            legacy: HashMap::new(),
            defer_ssh: true,
        };
    }
    let load = load_startup(runtime);
    let savable = can_save(&load);
    let legacy = if restore_terminal_content {
        legacy::read_saved(runtime, &restored_tab_ids(&load))
    } else {
        HashMap::new()
    };
    StartupWorkspace {
        load,
        persistence: WorkspacePersistence::start(runtime, savable),
        restore: true,
        legacy,
        defer_ssh: true,
    }
}

fn restored_tab_ids(load: &WorkspaceLoad) -> Vec<String> {
    match load {
        WorkspaceLoad::Readable { snapshot, .. } => {
            snapshot.tabs.iter().map(|tab| tab.id.clone()).collect()
        }
        WorkspaceLoad::Empty | WorkspaceLoad::Unreadable { .. } | WorkspaceLoad::Future { .. } => {
            Vec::new()
        }
    }
}

/// Best-effort fallback for quit paths that bypass the window close gate.
/// The tabs are still live here, so the final save carries what they show now
/// rather than what the last debounced save collected.
pub(in crate::app::window) fn install_quit_flush(
    persistence: WorkspacePersistence,
    prototype: WeakEntity<Prototype>,
    cx: &mut App,
) {
    cx.on_app_quit(move |cx| {
        let scrollback = prototype
            .update(cx, |prototype, _| prototype.scrollback_snapshots())
            .unwrap_or_default();
        let persistence = persistence.clone();
        async move {
            if let Err(error) = persistence.flush_latest_with_scrollback(scrollback).await {
                eprintln!("tterm-gpui: failed to save the workspace: {error}");
            }
        }
    })
    .detach();
}

#[cfg(test)]
pub(in crate::app::window) fn test_startup(runtime: &Handle) -> StartupWorkspace {
    StartupWorkspace {
        load: WorkspaceLoad::Empty,
        persistence: WorkspacePersistence::start(runtime, false),
        restore: false,
        legacy: HashMap::new(),
        defer_ssh: false,
    }
}

impl Prototype {
    /// Builds the canonical tabs and pane groups, translating internal keys
    /// back to the persisted ids. This runs on lifecycle changes, never from
    /// `render`, so terminal output does not clone the workspace.
    pub(in crate::app::window) fn workspace_snapshot(&self, cx: &App) -> Option<WorkspaceSnapshot> {
        let resume_enabled = self.factory.config.read(cx).config().resume_agent_sessions;
        let active_tab_id = Some(self.tabs.active().saved_id.clone());
        let mut tabs = Vec::with_capacity(self.tabs.len());
        let mut ids = HashMap::with_capacity(self.tabs.len());
        for (internal, tab) in self.tabs.ordered() {
            ids.insert(internal, tab.saved_id.clone());
            // The saved tab keeps its clean title: an automatically named local
            // tab is kept current by its directory, and neither a running
            // command nor a program's OSC title is ever written here.
            let mut saved = tab.saved().clone();
            saved.set_id(tab.saved_id.clone());
            if tab.may_resume_agent()
                && let Some(connection) = saved.connection.clone()
            {
                let mut connection = connection;
                let resume = resume_enabled
                    .then(|| tab.agent_resume())
                    .flatten()
                    .and_then(|resume| serde_json::to_value(resume).ok());
                connection.set_agent_resume(resume);
                saved.set_connection(Some(connection));
            }
            tabs.push(saved);
        }
        Some(WorkspaceSnapshot {
            tabs,
            active_tab_id,
            groups: self.splits.saved_groups(|id| ids.get(&id).cloned()),
        })
    }

    /// The snapshots of the live sessions, keyed by the ids the workspace
    /// saves so the next launch can match them to its restored tabs.
    fn scrollback_snapshots(&self) -> Vec<ScrollbackSnapshot> {
        let saved_ids: HashMap<&str, &str> = self
            .tabs
            .ordered()
            .filter_map(|(_, tab)| {
                let binding = tab.binding.as_ref()?;
                Some((binding.tab_id(), tab.saved_id()))
            })
            .collect();
        self.factory
            .sessions
            .scrollback_snapshots(|tab_id| saved_ids.get(tab_id).map(|id| (*id).to_string()))
    }

    /// Mirrors the latest snapshot and scrollback for the quit fallback.
    /// Normal closes build and flush fresh values instead of trusting this
    /// slot.
    pub(in crate::app::window) fn publish_workspace(&self, cx: &App) {
        let snapshot = self.workspace_snapshot(cx);
        let scrollback = self.scrollback_snapshots();
        self.workspace.publish_with_scrollback(snapshot, scrollback);
    }

    /// Mirrors the latest layout for the quit fallback without recapturing
    /// every tab's scrollback on the UI thread.
    pub(in crate::app::window) fn publish_workspace_metadata(&self, cx: &App) {
        let snapshot = self.workspace_snapshot(cx);
        self.workspace.publish_snapshot_only(snapshot);
    }

    /// Applies the restored layout to the views built for it.
    ///
    /// A terminal view starts visible, so every restored tab is treated as
    /// previously visible. The first refresh can then hide the views covered
    /// by a restored zoom and activate the panes that are actually in sight.
    pub(in crate::app::window) fn initialize_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restored = self.tabs.ordered().map(|(id, _)| id).collect();
        self.refresh_panes(restored, window, cx);
        self.mark_workspace_dirty(cx);
    }

    /// Coalesces workspace changes for one second before saving.
    pub(in crate::app::window) fn mark_workspace_dirty(&mut self, cx: &mut Context<Self>) -> bool {
        if self.closing || !self.workspace.can_save() {
            return false;
        }
        self.publish_workspace_metadata(cx);
        self.schedule_workspace_save(cx);
        true
    }

    fn schedule_workspace_save(&mut self, cx: &mut Context<Self>) {
        if self.closing || !self.workspace.can_save() || self.workspace_timer.is_some() {
            return;
        }
        self.workspace_timer = Some(cx.spawn(async move |prototype, cx| {
            cx.background_executor().timer(save::SAVE_DEBOUNCE).await;
            let _ = prototype.update(cx, |prototype, cx| {
                prototype.workspace_timer = None;
                if prototype.closing {
                    return;
                }
                prototype.save_workspace(cx);
            });
        }));
    }

    fn save_workspace(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(snapshot) = self.workspace_snapshot(cx) else {
            return;
        };
        let scrollback = self.scrollback_snapshots();
        self.workspace
            .publish_with_scrollback(Some(snapshot.clone()), scrollback.clone());
        let Some(queue) = self.workspace.queue() else {
            return;
        };
        cx.spawn(async move |_, _| {
            let save = save::WorkspaceSave {
                snapshot,
                scrollback,
            };
            if let Err(error) = queue.flush(save).await {
                eprintln!("tterm-gpui: failed to save the workspace: {error}");
            }
        })
        .detach();
    }

    /// A persisted id that no current tab owns.
    pub(in crate::app::window) fn next_saved_id(&mut self) -> String {
        let tabs = &self.tabs;
        let editors = &self.remote_editors;
        Self::take_saved_id(&mut self.next_saved_tab, |id| {
            tabs.ordered().any(|(_, tab)| tab.saved_id() == id)
                || editors.saved_ids().any(|saved_id| saved_id == id)
        })
    }

    pub(in crate::app::window) fn take_saved_id(
        next: &mut u64,
        is_taken: impl Fn(&str) -> bool,
    ) -> String {
        loop {
            let number = (*next).max(1);
            *next = if number == u64::MAX { 1 } else { number + 1 };
            let id = format!("tab-{number}");
            if !is_taken(&id) {
                return id;
            }
        }
    }

    pub(in crate::app::window) fn set_agent_resume(
        &mut self,
        tab: usize,
        resume: Option<AgentResumeSession>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(tab) else {
            return;
        };
        if tab.agent_resume() == resume.as_ref() {
            return;
        }
        tab.set_agent_resume(resume);
        self.save_workspace_metadata_now(cx);
    }

    /// Writes the workspace metadata immediately so a force-close cannot lose
    /// a live agent resume change, without rescanning every tab's scrollback.
    fn save_workspace_metadata_now(&mut self, cx: &mut Context<Self>) {
        if self.closing || !self.workspace.can_save() {
            return;
        }
        self.workspace_timer.take();
        let Some(snapshot) = self.workspace_snapshot(cx) else {
            return;
        };
        self.workspace
            .publish_with_scrollback(Some(snapshot.clone()), Vec::new());
        let Some(queue) = self.workspace.queue() else {
            return;
        };
        cx.spawn(async move |_, _| {
            let save = save::WorkspaceSave {
                snapshot,
                scrollback: Vec::new(),
            };
            if let Err(error) = queue.flush(save).await {
                eprintln!("tterm-gpui: failed to save the workspace: {error}");
            }
        })
        .detach();
    }

    /// Flushes the workspace before geometry, then removes the window. The
    /// platform close callback and the automation endpoint share this gate so
    /// a close cannot overtake a debounced or final save.
    ///
    /// A failed flush keeps the window open, records why in `close_error`, and
    /// unlocks the gate so a later close can retry. While the gate is busy, a
    /// repeated close neither saves again nor removes the window.
    pub(in crate::app::window) fn begin_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.closing {
            return false;
        }
        self.closing = true;
        self.close_error = None;
        self.workspace_timer.take();
        let snapshot = self.workspace_snapshot(cx);
        let scrollback = self.scrollback_snapshots();
        self.workspace
            .publish_with_scrollback(snapshot.clone(), scrollback.clone());
        let (geometry, geometry_queue) = {
            let geometry = self.ui.geometry.read(cx);
            (geometry.latest(), geometry.queue())
        };
        let prototype = cx.entity().downgrade();
        let workspace = self.workspace.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = async {
                if let Some(snapshot) = snapshot
                    && let Err(error) = workspace.flush_with_scrollback(snapshot, scrollback).await
                {
                    return Err(save_error("workspace", &error));
                }
                if let Some(geometry) = geometry
                    && let Err(error) = geometry_queue.flush(geometry).await
                {
                    return Err(save_error("window layout", &error));
                }
                Ok(())
            }
            .await;
            let succeeded = result.is_ok();
            cx.update(|cx| {
                let updated = prototype.update(cx, |prototype, cx| match result {
                    Ok(()) => {
                        prototype.close_error = None;
                    }
                    Err(error) => {
                        prototype.closing = false;
                        prototype.close_error = Some(error);
                        cx.notify();
                    }
                });
                if let Err(error) = updated {
                    eprintln!("tterm-gpui: the close gate could not update the prototype: {error}");
                    return;
                }
                if succeeded
                    && let Err(error) =
                        window_handle.update(cx, |_, window, _| window.remove_window())
                {
                    eprintln!("tterm-gpui: the close gate could not remove the window: {error}");
                }
            });
        })
        .detach();
        false
    }
}

/// A failed final write, phrased so the user knows the window stayed open and
/// how to try again.
fn save_error(what: &str, error: &str) -> String {
    format!("Could not save the {what}: {error}. The window stays open; close it again to retry.")
}

/// The saved identity of one tab, which the workspace write and the session
/// manager share.
impl WindowTab {
    pub(in crate::app::window) fn saved_id(&self) -> &str {
        &self.saved_id
    }

    pub(in crate::app::window) fn saved(&self) -> &tterm_core::workspace::tab::Tab {
        &self.saved
    }

    pub(in crate::app::window) fn agent_resume(&self) -> Option<&AgentResumeSession> {
        self.agent_resume.as_ref()
    }

    pub(in crate::app::window) fn set_agent_resume(&mut self, resume: Option<AgentResumeSession>) {
        self.agent_resume = resume;
    }

    pub(in crate::app::window) fn may_resume_agent(&self) -> bool {
        self.may_resume_agent
    }
}
