//! The brief "being read" mark an MCP `read_session` call leaves on a tab.
//!
//! The event names only the tab, and the mark lives in the window rather than
//! on the tab itself so closing a tab and reopening its saved record never
//! revives a stale mark.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::Context;

use crate::app::window::Prototype;

/// How long a read mark stays visible before its background timer clears it.
pub(crate) const READ_MARK_TTL: Duration = Duration::from_secs(2);

/// The tabs that currently show a read mark, each with the generation of the
/// timer that will clear it.
#[derive(Default)]
pub(crate) struct ReadMarks {
    marked: HashMap<String, u64>,
    next_generation: u64,
}

impl ReadMarks {
    /// Marks one tab and returns the generation that owns its timer.
    pub(crate) fn mark(&mut self, tab_id: &str) -> u64 {
        self.next_generation = self.next_generation.wrapping_add(1);
        let generation = self.next_generation;
        self.marked.insert(tab_id.to_string(), generation);
        generation
    }

    /// Clears a mark only when the timer that ran still owns it, so a later
    /// read of the same tab restarts the countdown instead of being cleared by
    /// the earlier timer.
    pub(crate) fn clear_if(&mut self, tab_id: &str, generation: u64) -> bool {
        if self.marked.get(tab_id) != Some(&generation) {
            return false;
        }
        self.marked.remove(tab_id);
        true
    }

    /// Drops one tab's mark, for a tab that is being closed.
    pub(crate) fn remove(&mut self, tab_id: &str) {
        self.marked.remove(tab_id);
    }

    /// Whether one binding tab id is marked.
    #[cfg(test)]
    pub(crate) fn is_marked(&self, tab_id: &str) -> bool {
        self.marked.contains_key(tab_id)
    }

    /// The first binding tab id in `ids` that carries a mark.
    pub(crate) fn marked<'a>(&self, ids: &'a [String]) -> Option<&'a str> {
        ids.iter()
            .find(|tab_id| self.marked.contains_key(tab_id.as_str()))
            .map(String::as_str)
    }
}

impl Prototype {
    /// Shows the being-read mark on one tab and starts its background timer.
    pub(crate) fn mark_mcp_tab_read(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let generation = self.mcp_read_marks.mark(tab_id);
        let owned_tab = tab_id.to_string();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(READ_MARK_TTL).await;
            let _ = this.update(cx, |this, cx| {
                if this.mcp_read_marks.clear_if(owned_tab.as_str(), generation) {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Drops a closed tab's read mark so a saved tab reusing the id stays
    /// unmarked.
    pub(crate) fn forget_mcp_tab_read(&mut self, tab_id: &str) {
        self.mcp_read_marks.remove(tab_id);
    }
}

#[cfg(test)]
mod tests {
    use super::ReadMarks;

    #[test]
    fn a_later_mark_restarts_the_timer_and_closing_drops_it() {
        let mut marks = ReadMarks::default();
        let first = marks.mark("gpui-1");
        assert!(marks.is_marked("gpui-1"));
        assert_eq!(
            marks.marked(&["gpui-2".to_string(), "gpui-1".to_string()]),
            Some("gpui-1")
        );

        let second = marks.mark("gpui-1");
        assert!(
            !marks.clear_if("gpui-1", first),
            "the older timer must not clear the restart"
        );
        assert!(marks.is_marked("gpui-1"));
        assert!(marks.clear_if("gpui-1", second));
        assert!(!marks.is_marked("gpui-1"));

        marks.mark("gpui-1");
        marks.remove("gpui-1");
        assert!(!marks.is_marked("gpui-1"));
    }
}
