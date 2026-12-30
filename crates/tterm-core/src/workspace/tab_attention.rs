//! Marks on tabs the user is not looking at, from `src/lib/tabAttention.ts`.
//!
//! The TypeScript module keeps its marks in module globals and exposes React
//! hooks. Native code owns one [`TabAttentionStore`] and queries it directly;
//! the GPUI workspace view subscribes through its own update mechanism.

use indexmap::IndexMap;

/// How strongly a tab asks for attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TabAttentionLevel {
    /// The tab has new output.
    Activity,
    /// The terminal bell rang in the tab.
    Bell,
    /// The tab raised a system notification.
    Notification,
}

/// The current time in Unix seconds, or zero if the system clock is before
/// the Unix epoch.
fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn attention_rank(level: TabAttentionLevel) -> u8 {
    match level {
        TabAttentionLevel::Activity => 1,
        TabAttentionLevel::Bell => 2,
        TabAttentionLevel::Notification => 3,
    }
}

/// The stronger of two attention levels.
pub fn stronger_attention(
    current: Option<TabAttentionLevel>,
    next: TabAttentionLevel,
) -> TabAttentionLevel {
    match current {
        Some(current) if attention_rank(current) >= attention_rank(next) => current,
        _ => next,
    }
}

/// What an AI agent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentActivity {
    /// The agent is working.
    Processing,
    /// The agent waits for the user.
    Waiting,
}

/// What a tab shows while an agent in it is busy or asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentStatus {
    /// The agent's name, such as `claude` or `codex`.
    pub agent: String,
    /// What the agent is doing.
    pub activity: AgentActivity,
}

/// How long a command must run before its tab shows it.
pub const RUNNING_COMMAND_DELAY_MS: u64 = 1000;

#[derive(Debug, Clone)]
struct PendingCommand {
    command: String,
    due_ms: u64,
}

/// An agent a pane's shell is starting or running, shown until the agent
/// reports for itself or, while the hint is still a guess, until it expires.
/// A hint only picks the tab's icon; it never says what the agent does.
#[derive(Debug, Clone)]
struct AgentHint {
    agent: String,
    /// `None` once the shell's own command line confirmed the agent, which
    /// keeps the hint until a prompt, a finished command or another command
    /// line clears it.
    expires_at_ms: Option<u64>,
}

type NotificationListener = Box<dyn FnMut(u64)>;
type ActivityListener = Box<dyn FnMut(Option<AgentActivity>)>;

/// Marks, notifications and agent state kept for the whole workspace.
#[derive(Default)]
pub struct TabAttentionStore {
    marks: IndexMap<String, TabAttentionLevel>,
    unseen_notifications: IndexMap<String, u64>,
    agent_statuses: IndexMap<String, AgentStatus>,
    running_agents: IndexMap<String, String>,
    agent_hints: IndexMap<String, AgentHint>,
    running_commands: IndexMap<String, String>,
    pending_commands: IndexMap<String, PendingCommand>,
    password_prompts: IndexMap<String, ()>,
    last_active_at: IndexMap<String, u64>,
    listeners: Vec<(u64, NotificationListener)>,
    next_listener_id: u64,
    activity_listeners: Vec<ActivityListener>,
}

impl TabAttentionStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn emit(&mut self) {
        let total = self.unseen_notification_total();
        for (_, listener) in &mut self.listeners {
            listener(total);
        }
        let activity = self.agent_activity_summary();
        for listener in &mut self.activity_listeners {
            listener(activity);
        }
    }

    /// Records the tab's last activity time in Unix seconds.
    pub fn note_tab_activity(&mut self, tab_id: &str, unix_secs: u64) {
        self.last_active_at.insert(tab_id.to_owned(), unix_secs);
    }

    /// The tab's last activity time in Unix seconds, when recorded.
    pub fn tab_last_active_at(&self, tab_id: &str) -> Option<u64> {
        self.last_active_at.get(tab_id).copied()
    }

    /// Raises a tab's mark to at least `level`. Returns whether the mark
    /// changed.
    pub fn mark_tab_attention(&mut self, tab_id: &str, level: TabAttentionLevel) -> bool {
        self.note_tab_activity(tab_id, now_unix_secs());
        let current = self.marks.get(tab_id).copied();
        let next = stronger_attention(current, level);
        if current == Some(next) {
            return false;
        }
        self.marks.insert(tab_id.to_owned(), next);
        self.emit();
        true
    }

    /// Answers a tab's mark and unseen notifications because the user looked
    /// at it. Returns whether anything was cleared.
    pub fn clear_tab_attention(&mut self, tab_id: &str) -> bool {
        self.note_tab_activity(tab_id, now_unix_secs());
        if !self.marks.contains_key(tab_id) && !self.unseen_notifications.contains_key(tab_id) {
            return false;
        }
        self.marks.shift_remove(tab_id);
        self.unseen_notifications.shift_remove(tab_id);
        self.emit();
        true
    }

    /// Drops every mark, notification, agent and activity entry kept for a
    /// closed tab.
    pub fn remove_tab(&mut self, tab_id: &str) {
        let mut changed = self.marks.shift_remove(tab_id).is_some();
        changed |= self.unseen_notifications.shift_remove(tab_id).is_some();
        changed |= self.agent_statuses.shift_remove(tab_id).is_some();
        changed |= self.running_agents.shift_remove(tab_id).is_some();
        changed |= self.agent_hints.shift_remove(tab_id).is_some();
        changed |= self.running_commands.shift_remove(tab_id).is_some();
        changed |= self.pending_commands.shift_remove(tab_id).is_some();
        changed |= self.password_prompts.shift_remove(tab_id).is_some();
        self.last_active_at.shift_remove(tab_id);
        if changed {
            self.emit();
        }
    }

    /// Counts a system notification a tab raised while the user looked away.
    /// Returns whether the count changed, which is always true.
    pub fn count_tab_notification(&mut self, tab_id: &str) -> bool {
        self.note_tab_activity(tab_id, now_unix_secs());
        *self
            .unseen_notifications
            .entry(tab_id.to_owned())
            .or_insert(0) += 1;
        self.emit();
        true
    }

    /// The number of notifications no one has looked at yet.
    pub fn unseen_notification_total(&self) -> u64 {
        self.unseen_notifications.values().sum()
    }

    /// Hears the unseen notification total now and whenever it changes.
    /// Returns an id for [`Self::stop_watching_unseen_notification_total`].
    pub fn watch_unseen_notification_total(&mut self, listener: impl Fn(u64) + 'static) -> u64 {
        let mut last = self.unseen_notification_total();
        listener(last);
        let id = self.next_listener_id;
        self.next_listener_id += 1;
        self.listeners.push((
            id,
            Box::new(move |total| {
                if total == last {
                    return;
                }
                last = total;
                listener(total);
            }),
        ));
        id
    }

    /// Stops a notification-total listener.
    pub fn stop_watching_unseen_notification_total(&mut self, id: u64) {
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
    }

    /// What the agents across every tab are doing, the most urgent first: an
    /// agent waiting on the user outranks any number of agents at work, and
    /// `None` means no tab has a busy or asking agent.
    pub fn agent_activity_summary(&self) -> Option<AgentActivity> {
        let mut summary = None;
        for status in self.agent_statuses.values() {
            match status.activity {
                AgentActivity::Waiting => return Some(AgentActivity::Waiting),
                AgentActivity::Processing => summary = Some(AgentActivity::Processing),
            }
        }
        summary
    }

    /// Hears [`Self::agent_activity_summary`] now and whenever it changes,
    /// for an indicator outside any one tab, such as the tray icon.
    pub fn watch_agent_activity(&mut self, listener: impl Fn(Option<AgentActivity>) + 'static) {
        let mut last = self.agent_activity_summary();
        listener(last);
        self.activity_listeners.push(Box::new(move |activity| {
            if activity != last {
                last = activity;
                listener(activity);
            }
        }));
    }

    /// The mark on a tab, if any.
    pub fn get_tab_attention(&self, tab_id: &str) -> Option<TabAttentionLevel> {
        self.marks.get(tab_id).copied()
    }

    /// Sets or clears what an agent in a tab is doing. Returns whether the
    /// store emitted a change; like the TypeScript setter, setting a status
    /// emits even when it is equal to the current one.
    pub fn set_tab_agent_status(&mut self, tab_id: &str, status: Option<AgentStatus>) -> bool {
        match status {
            Some(status) => {
                self.note_tab_activity(tab_id, now_unix_secs());
                self.agent_statuses.insert(tab_id.to_owned(), status);
            }
            None => {
                if self.agent_statuses.shift_remove(tab_id).is_none() {
                    return false;
                }
            }
        }
        self.emit();
        true
    }

    /// Sets or clears the AI agent running in a tab. Returns whether the
    /// store emitted a change; the comparison uses the raw value, as the
    /// TypeScript setter does.
    pub fn set_tab_running_agent(&mut self, tab_id: &str, agent: Option<&str>) -> bool {
        if agent.is_some_and(|agent| !agent.is_empty()) {
            self.note_tab_activity(tab_id, now_unix_secs());
        }
        let current = self.running_agents.get(tab_id).map(String::as_str);
        if current == agent {
            return false;
        }
        match agent.filter(|agent| !agent.is_empty()) {
            Some(agent) => {
                self.running_agents
                    .insert(tab_id.to_owned(), agent.to_owned());
            }
            None => {
                self.running_agents.shift_remove(tab_id);
            }
        }
        self.emit();
        true
    }

    /// Shows a speculative agent a pane's shell is starting until the agent
    /// reports for itself or the hint expires at `expires_at_ms`. A missing or
    /// blank name clears the hint. Returns whether the store emitted a change;
    /// setting the same agent with the same deadline announces nothing.
    pub fn set_tab_running_agent_hint(
        &mut self,
        tab_id: &str,
        agent: Option<&str>,
        expires_at_ms: u64,
    ) -> bool {
        let next = agent.map(str::trim).filter(|agent| !agent.is_empty());
        let Some(agent) = next else {
            return self.clear_tab_running_agent_hint(tab_id);
        };
        self.note_tab_activity(tab_id, now_unix_secs());
        let unchanged = self
            .agent_hints
            .get(tab_id)
            .is_some_and(|hint| hint.agent == agent && hint.expires_at_ms == Some(expires_at_ms));
        if unchanged {
            return false;
        }
        self.agent_hints.insert(
            tab_id.to_owned(),
            AgentHint {
                agent: agent.to_owned(),
                expires_at_ms: Some(expires_at_ms),
            },
        );
        self.emit();
        true
    }

    /// Confirms the agent a pane's shell reported on its command line. A
    /// confirmed hint has no deadline and lasts until a prompt, a finished
    /// command or another command line clears it. A blank name is ignored.
    /// Returns whether the store emitted a change; confirming the same agent
    /// again announces nothing.
    pub fn confirm_tab_running_agent_hint(&mut self, tab_id: &str, agent: &str) -> bool {
        let agent = agent.trim();
        if agent.is_empty() {
            return false;
        }
        self.note_tab_activity(tab_id, now_unix_secs());
        let unchanged = self
            .agent_hints
            .get(tab_id)
            .is_some_and(|hint| hint.agent == agent && hint.expires_at_ms.is_none());
        if unchanged {
            return false;
        }
        self.agent_hints.insert(
            tab_id.to_owned(),
            AgentHint {
                agent: agent.to_owned(),
                expires_at_ms: None,
            },
        );
        self.emit();
        true
    }

    /// Makes the current hint last until it is cleared, once the shell starts
    /// the command the hint names. Returns whether a speculative hint became
    /// confirmed; no hint and an already confirmed one change nothing.
    pub fn confirm_pending_tab_running_agent_hint(&mut self, tab_id: &str) -> bool {
        let confirmed = self
            .agent_hints
            .get_mut(tab_id)
            .is_some_and(|hint| hint.expires_at_ms.take().is_some());
        if !confirmed {
            return false;
        }
        self.emit();
        true
    }

    /// Drops a pane's speculative hint while keeping an agent the shell's own
    /// command line confirmed. Returns whether a speculative hint was there to
    /// drop.
    pub fn clear_pending_tab_running_agent_hint(&mut self, tab_id: &str) -> bool {
        let speculative = self
            .agent_hints
            .get(tab_id)
            .is_some_and(|hint| hint.expires_at_ms.is_some());
        if !speculative {
            return false;
        }
        self.agent_hints.shift_remove(tab_id);
        self.emit();
        true
    }

    /// Drops a pane's hint, confirmed or speculative, because its agent
    /// reported or because its shell or tab ended. A confirmed running agent
    /// or agent status survives. Returns whether a hint was there to drop.
    pub fn clear_tab_running_agent_hint(&mut self, tab_id: &str) -> bool {
        if self.agent_hints.shift_remove(tab_id).is_none() {
            return false;
        }
        self.emit();
        true
    }

    /// Drops a pane's speculative hint once `now_ms` reaches its deadline,
    /// which the view's clock passes in. A confirmed hint never expires.
    /// Returns whether a hint was there to drop.
    pub fn expire_tab_running_agent_hints(&mut self, tab_id: &str, now_ms: u64) -> bool {
        let expired = self.agent_hints.get(tab_id).is_some_and(|hint| {
            hint.expires_at_ms
                .is_some_and(|deadline| now_ms >= deadline)
        });
        if !expired {
            return false;
        }
        self.agent_hints.shift_remove(tab_id);
        self.emit();
        true
    }

    /// Starts or clears the command a tab's shell runs. The command appears
    /// once [`RUNNING_COMMAND_DELAY_MS`] has passed; call [`Self::advance_to`]
    /// from the view's clock. Returns whether any stored state changed,
    /// including scheduling or replacing a pending command.
    pub fn set_tab_running_command(
        &mut self,
        tab_id: &str,
        command: Option<&str>,
        now_ms: u64,
    ) -> bool {
        if command.is_some_and(|command| !command.is_empty()) {
            self.note_tab_activity(tab_id, now_unix_secs());
        }
        let pending_changed = self.pending_commands.shift_remove(tab_id).is_some();
        let scheduled = if let Some(command) = command.filter(|command| !command.is_empty()) {
            self.pending_commands.insert(
                tab_id.to_owned(),
                PendingCommand {
                    command: command.to_owned(),
                    due_ms: now_ms.saturating_add(RUNNING_COMMAND_DELAY_MS),
                },
            );
            true
        } else {
            false
        };
        let running_changed = self.running_commands.shift_remove(tab_id).is_some();
        if running_changed {
            self.emit();
        }
        pending_changed || scheduled || running_changed
    }

    /// The earliest time a pending command becomes visible, if any. A view
    /// can schedule one wake-up at this time instead of polling.
    pub fn next_due_ms(&self) -> Option<u64> {
        self.pending_commands
            .values()
            .map(|pending| pending.due_ms)
            .min()
    }

    /// Applies pending command timers up to `now_ms`. Returns whether any
    /// command became visible.
    pub fn advance_to(&mut self, now_ms: u64) -> bool {
        let due: Vec<(String, String)> = self
            .pending_commands
            .iter()
            .filter(|(_, pending)| pending.due_ms <= now_ms)
            .map(|(tab_id, pending)| (tab_id.clone(), pending.command.clone()))
            .collect();
        let changed = !due.is_empty();
        for (tab_id, command) in due {
            self.pending_commands.shift_remove(&tab_id);
            self.running_commands.insert(tab_id, command);
            self.emit();
        }
        changed
    }

    /// Whether the tab's session waits at a password prompt. Returns whether
    /// the state changed.
    pub fn set_tab_password_prompt(&mut self, tab_id: &str, waiting: bool) -> bool {
        let current = self.password_prompts.contains_key(tab_id);
        if current == waiting {
            return false;
        }
        if waiting {
            self.note_tab_activity(tab_id, now_unix_secs());
            self.password_prompts.insert(tab_id.to_owned(), ());
        } else {
            self.password_prompts.shift_remove(tab_id);
        }
        self.emit();
        true
    }

    /// The strongest mark on any of the tabs.
    pub fn tab_attention(&self, tab_ids: &[String]) -> Option<TabAttentionLevel> {
        tab_ids.iter().fold(None, |level, tab_id| {
            match self.marks.get(tab_id).copied() {
                Some(mark) => Some(stronger_attention(level, mark)),
                None => level,
            }
        })
    }

    /// What an agent does in the first tab that has one.
    pub fn tab_agent_status(&self, tab_ids: &[String]) -> Option<&AgentStatus> {
        tab_ids
            .iter()
            .find_map(|tab_id| self.agent_statuses.get(tab_id))
    }

    /// The AI agent a tab shows. A confirmed running agent in any pane wins
    /// over a hint, because only an agent's own report says it is there; a
    /// hint then fills the gap while the agent starts, whether the shell
    /// confirmed its command line or the hint is still a guess.
    pub fn tab_running_agent(&self, tab_ids: &[String]) -> Option<&str> {
        tab_ids
            .iter()
            .find_map(|tab_id| self.running_agents.get(tab_id).map(String::as_str))
            .or_else(|| {
                tab_ids
                    .iter()
                    .find_map(|tab_id| self.agent_hints.get(tab_id).map(|hint| hint.agent.as_str()))
            })
    }

    /// Whether any of the tabs waits at a password prompt.
    pub fn tab_password_prompt(&self, tab_ids: &[String]) -> bool {
        tab_ids
            .iter()
            .any(|tab_id| self.password_prompts.contains_key(tab_id))
    }

    /// The command each tab's shell runs, keyed by tab id.
    pub fn running_commands(&self) -> &IndexMap<String, String> {
        &self.running_commands
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::{AgentActivity, AgentStatus, TabAttentionLevel, TabAttentionStore};

    fn status(activity: AgentActivity) -> Option<AgentStatus> {
        Some(AgentStatus {
            agent: "claude".to_string(),
            activity,
        })
    }

    #[test]
    fn a_waiting_agent_outranks_working_ones_in_the_summary() {
        let mut store = TabAttentionStore::new();
        assert_eq!(store.agent_activity_summary(), None);
        store.set_tab_agent_status("one", status(AgentActivity::Processing));
        assert_eq!(
            store.agent_activity_summary(),
            Some(AgentActivity::Processing)
        );
        store.set_tab_agent_status("two", status(AgentActivity::Waiting));
        store.set_tab_agent_status("three", status(AgentActivity::Processing));
        assert_eq!(store.agent_activity_summary(), Some(AgentActivity::Waiting));
        store.set_tab_agent_status("two", None);
        assert_eq!(
            store.agent_activity_summary(),
            Some(AgentActivity::Processing)
        );
    }

    #[test]
    fn an_activity_watcher_hears_the_summary_only_when_it_changes() {
        let mut store = TabAttentionStore::new();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let sink = Rc::clone(&heard);
        store.watch_agent_activity(move |activity| sink.borrow_mut().push(activity));

        store.set_tab_agent_status("one", status(AgentActivity::Processing));
        store.set_tab_agent_status("two", status(AgentActivity::Processing));
        store.mark_tab_attention("one", TabAttentionLevel::Bell);
        store.set_tab_agent_status("two", status(AgentActivity::Waiting));
        store.set_tab_agent_status("two", None);
        store.set_tab_agent_status("one", None);

        assert_eq!(
            *heard.borrow(),
            [
                None,
                Some(AgentActivity::Processing),
                Some(AgentActivity::Waiting),
                Some(AgentActivity::Processing),
                None,
            ]
        );
    }

    #[test]
    fn a_bell_mark_survives_a_weaker_activity_mark() {
        let mut store = TabAttentionStore::new();
        assert!(store.mark_tab_attention("ringing", TabAttentionLevel::Bell));
        assert!(!store.mark_tab_attention("ringing", TabAttentionLevel::Activity));
        assert_eq!(
            store.get_tab_attention("ringing"),
            Some(TabAttentionLevel::Bell)
        );
    }

    #[test]
    fn tracks_a_tabs_last_active_time_until_the_tab_is_removed() {
        let mut store = TabAttentionStore::new();
        assert_eq!(store.tab_last_active_at("tab-1"), None);
        store.note_tab_activity("tab-1", 1_700_000_000);
        assert_eq!(store.tab_last_active_at("tab-1"), Some(1_700_000_000));
        store.remove_tab("tab-1");
        assert_eq!(store.tab_last_active_at("tab-1"), None);
    }

    #[test]
    fn clearing_one_tabs_bell_leaves_another_tabs_mark() {
        let mut store = TabAttentionStore::new();
        store.mark_tab_attention("rung", TabAttentionLevel::Bell);
        store.mark_tab_attention("quiet", TabAttentionLevel::Bell);

        assert!(store.clear_tab_attention("rung"));
        assert!(store.get_tab_attention("rung").is_none());
        assert_eq!(
            store.get_tab_attention("quiet"),
            Some(TabAttentionLevel::Bell)
        );
    }
}
