//! Snapshots of every live session for a workspace write.
//!
//! The tab map is only locked while its bindings are cloned. Each model is
//! then read with the map unlocked, so opening or closing a tab never waits
//! for a large scrollback copy.

use std::rc::Rc;

use tterm_core::session_restore::scrollback::ScrollbackSnapshot;

use super::{SessionManager, TabBinding};

impl SessionManager {
    /// The current scrollback of every tab with a live session, keyed by the
    /// persisted id `saved_id` returns for the session's internal tab id.
    ///
    /// A session without a persisted tab is left out rather than written
    /// under an id the next launch cannot match.
    pub fn scrollback_snapshots(
        &self,
        mut saved_id: impl FnMut(&str) -> Option<String>,
    ) -> Vec<ScrollbackSnapshot> {
        let bindings: Vec<Rc<TabBinding>> = {
            let tabs = self.tabs();
            tabs.values().cloned().collect()
        };
        let mut snapshots: Vec<_> = bindings
            .iter()
            .filter_map(|binding| {
                let tab_id = saved_id(binding.tab_id())?;
                let mut snapshot = binding.session()?.scrollback_snapshot();
                snapshot.tab_id = tab_id;
                Some(snapshot)
            })
            .collect();
        snapshots.sort_by(|left, right| left.tab_id.cmp(&right.tab_id));
        snapshots
    }
}
