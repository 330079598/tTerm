//! The collapsed tabs' storage: one FIFO queue, or one map for this run.
//!
//! `useCollapsedTabsStorage.ts` runs every backend call after the one before,
//! because saving the sets deletes the terminal content they no longer name. The
//! same order matters here: reading the content of a set being opened has to
//! finish before the save that prunes it. Both therefore go through one queue,
//! and a window that cannot write its workspace keeps the sets in memory
//! instead of touching a database that is not there.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tterm_core::session_restore::collapsed::{
    load_collapsed_tabs_service, save_collapsed_content_service, save_collapsed_sets_service,
    take_collapsed_content_service,
};
use tterm_core::session_restore::scrollback::{SavedScrollback, ScrollbackSnapshot};
use tterm_core::workspace::collapsed_tabs::{CollapsedSet, content_keys_of, parse_collapsed_sets};

/// One storage answer: already known, or on its way from the queue.
pub(super) enum StorageCall<T> {
    /// The storage answered where it was asked.
    Ready(Result<T, String>),
    /// The queue answers once every job before this one has run.
    Pending(oneshot::Receiver<Result<T, String>>),
}

/// The collapsed tabs of one window and the terminal content kept for them.
#[derive(Clone)]
pub(super) struct CollapsedTabsStorage {
    mode: Mode,
}

#[derive(Clone)]
enum Mode {
    /// The database and the `collapsed-scrollback/` folder, through one queue.
    Queued(mpsc::UnboundedSender<StorageRequest>),
    /// This run only, for a window whose workspace has nowhere to be saved.
    InMemory(Rc<RefCell<MemoryStore>>),
}

impl CollapsedTabsStorage {
    /// The queue over the database and the terminal content folder.
    pub(super) fn persistent(runtime: &Handle) -> Self {
        let (sender, mut receiver) = mpsc::unbounded_channel::<StorageRequest>();
        runtime.spawn(async move {
            while let Some(request) = receiver.recv().await {
                apply(request).await;
            }
        });
        Self {
            mode: Mode::Queued(sender),
        }
    }

    /// Storage that keeps the sets in this window for as long as it is open.
    ///
    /// A window whose workspace cannot be saved must not write the collapsed
    /// tabs either: its sets would outlive tabs it could not restore. A test
    /// window uses the same storage, so no test reaches the real database or
    /// the user's own sets.
    pub(super) fn in_memory() -> Self {
        Self {
            mode: Mode::InMemory(Rc::new(RefCell::new(MemoryStore::default()))),
        }
    }

    /// The stored sets, newest first.
    pub(super) fn load(&self) -> StorageCall<Vec<CollapsedSet>> {
        match &self.mode {
            Mode::InMemory(store) => StorageCall::Ready(Ok(store.borrow().sets.clone())),
            Mode::Queued(sender) => {
                StorageCall::Pending(reply_on(sender, |reply| StorageRequest::Load { reply }))
            }
        }
    }

    /// Replaces the stored sets and prunes the content they no longer name.
    pub(super) fn save_sets(&self, sets: Vec<CollapsedSet>) -> StorageCall<()> {
        match &self.mode {
            Mode::InMemory(store) => {
                store.borrow_mut().save_sets(&sets);
                StorageCall::Ready(Ok(()))
            }
            Mode::Queued(sender) => StorageCall::Pending(reply_on(sender, move |reply| {
                StorageRequest::SaveSets { sets, reply }
            })),
        }
    }

    /// Keeps what the collapsed terminals showed, each under its key.
    pub(super) fn save_content(&self, snapshots: Vec<ScrollbackSnapshot>) -> StorageCall<()> {
        match &self.mode {
            Mode::InMemory(store) => {
                store.borrow_mut().save_content(&snapshots);
                StorageCall::Ready(Ok(()))
            }
            Mode::Queued(sender) => StorageCall::Pending(reply_on(sender, move |reply| {
                StorageRequest::SaveContent { snapshots, reply }
            })),
        }
    }

    /// Reads the content kept under `keys` and lets go of it.
    pub(super) fn take_content(&self, keys: Vec<String>) -> StorageCall<Vec<SavedScrollback>> {
        match &self.mode {
            Mode::InMemory(store) => StorageCall::Ready(store.borrow_mut().take_content(&keys)),
            Mode::Queued(sender) => StorageCall::Pending(reply_on(sender, move |reply| {
                StorageRequest::TakeContent { keys, reply }
            })),
        }
    }
}

/// Sends one job and hands back the channel its answer arrives on.
fn reply_on<T>(
    sender: &mpsc::UnboundedSender<StorageRequest>,
    job: impl FnOnce(oneshot::Sender<Result<T, String>>) -> StorageRequest,
) -> oneshot::Receiver<Result<T, String>> {
    let (reply, answered) = oneshot::channel();
    // A sender that is gone only happens while the window closes; the awaiting
    // task then reports the dropped answer as an error.
    let _ = sender.send(job(reply));
    answered
}

/// One queued storage job.
enum StorageRequest {
    Load {
        reply: oneshot::Sender<Result<Vec<CollapsedSet>, String>>,
    },
    SaveSets {
        sets: Vec<CollapsedSet>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    SaveContent {
        snapshots: Vec<ScrollbackSnapshot>,
        reply: oneshot::Sender<Result<(), String>>,
    },
    TakeContent {
        keys: Vec<String>,
        reply: oneshot::Sender<Result<Vec<SavedScrollback>, String>>,
    },
}

/// Runs one job, in the order the queue received it.
async fn apply(request: StorageRequest) {
    match request {
        StorageRequest::Load { reply } => {
            let sets = load_collapsed_tabs_service()
                .await
                .map(|value| parse_collapsed_sets(&value));
            let _ = reply.send(sets);
        }
        StorageRequest::SaveSets { sets, reply } => {
            let _ = reply.send(save_collapsed_sets_service(sets).await);
        }
        StorageRequest::SaveContent { snapshots, reply } => {
            let _ = reply.send(save_collapsed_content_service(snapshots).await);
        }
        StorageRequest::TakeContent { keys, reply } => {
            let _ = reply.send(take_collapsed_content_service(keys).await);
        }
    }
}

/// The sets and content one window keeps when it cannot write them.
#[derive(Default)]
struct MemoryStore {
    sets: Vec<CollapsedSet>,
    content: HashMap<String, SavedScrollback>,
}

impl MemoryStore {
    fn save_sets(&mut self, sets: &[CollapsedSet]) {
        let mut keys = Vec::new();
        for group in sets.iter().flat_map(|set| set.groups.iter()) {
            keys.extend(content_keys_of(std::slice::from_ref(group)));
        }
        let kept = keys.into_iter().collect::<HashSet<_>>();
        self.content.retain(|key, _| kept.contains(key));
        self.sets = sets.to_vec();
    }

    fn save_content(&mut self, snapshots: &[ScrollbackSnapshot]) {
        let now = chrono::Utc::now().timestamp_millis();
        for snapshot in snapshots {
            self.content.insert(
                snapshot.tab_id.clone(),
                SavedScrollback {
                    tab_id: snapshot.tab_id.clone(),
                    content: snapshot.content.clone(),
                    saved_at: now,
                },
            );
        }
    }

    fn take_content(&mut self, keys: &[String]) -> Result<Vec<SavedScrollback>, String> {
        Ok(keys
            .iter()
            .filter_map(|key| self.content.remove(key))
            .collect())
    }
}

#[cfg(test)]
impl CollapsedTabsStorage {
    /// The sets the in-memory storage holds, for the window tests.
    pub(super) fn stored_sets(&self) -> Vec<CollapsedSet> {
        let Mode::InMemory(store) = &self.mode else {
            panic!("only the in-memory storage reports its sets");
        };
        store.borrow().sets.clone()
    }

    /// The content keys the in-memory storage still holds, for the window
    /// tests.
    pub(super) fn stored_content_keys(&self) -> Vec<String> {
        let Mode::InMemory(store) = &self.mode else {
            panic!("only the in-memory storage reports its content");
        };
        let mut keys = store.borrow().content.keys().cloned().collect::<Vec<_>>();
        keys.sort();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::CollapsedTabsStorage;
    use tterm_core::session_restore::scrollback::ScrollbackSnapshot;
    use tterm_core::workspace::collapsed_tabs::{
        CollapsedGroup, CollapsedSet, add_collapsed_set, remove_collapsed_group,
    };
    use tterm_core::workspace::pane_templates::LayoutShape;

    fn snapshot(key: &str) -> ScrollbackSnapshot {
        ScrollbackSnapshot {
            tab_id: key.to_string(),
            content: format!("{key} output\r\n"),
        }
    }

    fn group(id: &str, keys: &[Option<&str>]) -> CollapsedGroup {
        CollapsedGroup {
            id: id.to_string(),
            tabs: Vec::new(),
            content_keys: keys.iter().map(|key| key.map(str::to_owned)).collect(),
            shape: LayoutShape::Pane,
            active_index: 0,
        }
    }

    fn set(id: &str, groups: Vec<CollapsedGroup>) -> CollapsedSet {
        CollapsedSet {
            id: id.to_string(),
            collapsed_at: 1,
            groups,
        }
    }

    fn ready<T>(call: super::StorageCall<T>) -> Result<T, String> {
        match call {
            super::StorageCall::Ready(answer) => answer,
            super::StorageCall::Pending(_) => panic!("the in-memory storage answers inline"),
        }
    }

    #[test]
    fn saved_content_is_read_back_under_its_key() {
        let storage = CollapsedTabsStorage::in_memory();
        ready(storage.save_content(vec![snapshot("collapsed-a")])).unwrap();

        let taken = ready(storage.take_content(vec!["collapsed-a".to_string()])).unwrap();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].content, "collapsed-a output\r\n");
        assert!(
            storage.stored_content_keys().is_empty(),
            "reading content lets go of it"
        );
    }

    #[test]
    fn saving_the_sets_prunes_content_they_no_longer_name() {
        let storage = CollapsedTabsStorage::in_memory();
        let first = set("set-1", vec![group("group-1", &[Some("collapsed-a")])]);
        let second = set("set-2", vec![group("group-2", &[Some("collapsed-b")])]);
        ready(storage.save_sets(vec![first.clone(), second.clone()])).unwrap();
        ready(storage.save_content(vec![snapshot("collapsed-a"), snapshot("collapsed-b")]))
            .unwrap();
        assert_eq!(storage.stored_content_keys().len(), 2);

        let trimmed = add_collapsed_set(std::slice::from_ref(&first), second.clone());
        ready(storage.save_sets(remove_collapsed_group(&trimmed, "set-1", "group-1"))).unwrap();
        assert_eq!(
            storage.stored_content_keys(),
            vec!["collapsed-b".to_string()],
            "only the content a stored set names stays"
        );
        assert_eq!(storage.stored_sets().len(), 1);
    }

    #[test]
    fn an_empty_storage_lists_no_sets_and_returns_no_content() {
        let storage = CollapsedTabsStorage::in_memory();
        assert!(ready(storage.load()).unwrap().is_empty());
        let taken: Vec<_> = ready(storage.take_content(vec!["missing".to_string()])).unwrap();
        assert!(taken.is_empty());
    }
}
