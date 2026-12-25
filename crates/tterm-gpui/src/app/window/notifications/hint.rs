//! The agent hint a shell command raises before its agent reports.
//!
//! A command line that starts an agent is known the moment the user presses
//! Enter, long before the agent's own hooks say anything, so the tab strip can
//! show the agent's icon straight away. A typed line is only a guess and
//! expires on its own. The shell's OSC 633 E report names the command it runs,
//! so a known agent there is confirmed and lasts until a prompt, a finished
//! command or another command line ends it. No hint ever claims an agent
//! status.

use std::collections::BTreeMap;

use tterm_core::agents::command::agent_for_command_with_custom;
use tterm_core::agents::custom::CustomAgent;
use tterm_terminal::session_reports::SessionReport;

use super::{NotificationController, NotificationHooks};

/// How long a guessed hint names its agent before it expires.
pub(super) const AGENT_HINT_TTL_MS: u64 = 12_000;

/// How one typed line or one report changes a pane's hint.
pub(super) enum AgentHintChange {
    /// A typed line starts this agent; the guess expires.
    Set(String),
    /// The shell's reported command line starts this agent; it lasts until
    /// the hint is cleared.
    Confirm(String),
    /// The shell started running the command a typed hint names, so the hint
    /// is no longer a guess.
    ConfirmPending,
    /// The line or the report starts no agent.
    Clear,
    /// The input ends a guess but keeps an agent the shell confirmed.
    ClearPending,
}

/// One input event the notifications follow, as the window saw it.
pub(super) struct TabInput<'a> {
    /// The tab the input went to.
    pub tab_id: &'a str,
    /// The bytes the user typed or pasted.
    pub bytes: &'a [u8],
    /// Whether the shell runs a program rather than reading a prompt.
    pub in_program: bool,
    /// When the input arrived.
    pub now_ms: u64,
    /// Whether the tab is in sight.
    pub tab_visible: bool,
    /// Whether the tab owns the keyboard.
    pub tab_focused: bool,
}

/// The speculative hint a typed shell command line raises.
fn hint_for_command(
    command: &str,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> AgentHintChange {
    match agent_for_command_with_custom(command, custom_agents) {
        Some(agent) => AgentHintChange::Set(agent),
        None => AgentHintChange::Clear,
    }
}

/// The hint change a session report calls for, if it calls for one.
///
/// A prompt or a finished command ends any hint, and a command line names the
/// agent the shell starts: a known agent becomes a confirmed hint, and any
/// other command clears it. A started command confirms the hint a typed line
/// raised, since the shell now runs that line. An agent report is absent on
/// purpose: only the report the tracker accepts ends the hint, so a rejected
/// one leaves it alone.
pub(super) fn hint_for_report(
    report: &SessionReport,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<AgentHintChange> {
    match report {
        SessionReport::Prompt | SessionReport::CommandDone { .. } => Some(AgentHintChange::Clear),
        SessionReport::CommandLine(command) => Some(
            match agent_for_command_with_custom(command, custom_agents) {
                Some(agent) => AgentHintChange::Confirm(agent),
                None => AgentHintChange::Clear,
            },
        ),
        SessionReport::CommandStarted => Some(AgentHintChange::ConfirmPending),
        _ => None,
    }
}

impl NotificationController {
    /// Applies one hint change, waking the tab when the guessed hint it set
    /// runs out. A confirmed hint has no deadline, so it schedules nothing.
    ///
    /// Only a change repaints: an unchanged guess already has its deadline
    /// waiting.
    pub(super) fn apply_agent_hint(
        &mut self,
        tab_id: &str,
        change: AgentHintChange,
        now_ms: u64,
        hooks: &mut dyn NotificationHooks,
    ) {
        let changed = match change {
            AgentHintChange::Set(agent) => {
                let deadline = now_ms.saturating_add(AGENT_HINT_TTL_MS);
                let changed =
                    self.store()
                        .set_tab_running_agent_hint(tab_id, Some(&agent), deadline);
                if changed {
                    hooks.schedule_poll(tab_id.to_owned(), deadline);
                }
                changed
            }
            AgentHintChange::Confirm(agent) => {
                self.store().confirm_tab_running_agent_hint(tab_id, &agent)
            }
            AgentHintChange::ConfirmPending => {
                self.store().confirm_pending_tab_running_agent_hint(tab_id)
            }
            AgentHintChange::Clear => self.store().clear_tab_running_agent_hint(tab_id),
            AgentHintChange::ClearPending => {
                self.store().clear_pending_tab_running_agent_hint(tab_id)
            }
        };
        if changed {
            hooks.request_repaint();
        }
    }

    /// Drops a guessed hint whose deadline `now_ms` reached. A confirmed hint
    /// never expires.
    pub(super) fn expire_agent_hint(
        &mut self,
        tab_id: &str,
        now_ms: u64,
        hooks: &mut dyn NotificationHooks,
    ) {
        if self.store().expire_tab_running_agent_hints(tab_id, now_ms) {
            hooks.request_repaint();
        }
    }

    /// Follows typed input: Enter starts a command, Escape and Ctrl+C
    /// interrupt an agent, and other keys answer a waiting one.
    ///
    /// Only a line typed at a shell prompt reads as a command. Inside a
    /// program the keys belong to the program, so they neither raise a hint
    /// nor name a later shell command. Ctrl+C is the one key that drops a
    /// guessed hint either way; an agent the shell's command line confirmed
    /// survives it.
    pub(super) fn input(&mut self, input: TabInput<'_>, hooks: &mut dyn NotificationHooks) {
        let TabInput {
            tab_id,
            bytes,
            in_program,
            now_ms,
            tab_visible,
            tab_focused,
        } = input;
        if bytes.is_empty() {
            return;
        }
        // Replies the terminal sends for a program start with ESC and are
        // not the user answering anything.
        let interrupted = bytes == b"\x1b" || bytes.contains(&0x03);
        if !interrupted && bytes[0] != 0x1b {
            self.tab_mut(tab_id).tracker.answer();
        }
        let mut hint = None;
        let custom_agents = self.preferences.custom_agents.clone();
        let (mut events, signals) = {
            let tab = self.tab_mut(tab_id);
            if interrupted {
                tab.tracker.interrupt();
            }
            // Text a program consumed must not name the next shell command.
            if in_program {
                tab.typed.clear();
            }
            for character in String::from_utf8_lossy(bytes).chars() {
                match character {
                    '\r' | '\n' => {
                        if !in_program {
                            let line = tab.typed.trim();
                            if !line.is_empty() {
                                tab.timer.set_typed_command(line);
                                tab.timer.start(now_ms as i64);
                                hint = Some(hint_for_command(line, &custom_agents));
                            }
                        }
                        tab.typed.clear();
                        tab.tracker.submit(now_ms);
                    }
                    _ if in_program => {}
                    '\u{7f}' | '\u{8}' => {
                        tab.typed.pop();
                    }
                    '\u{3}' | '\u{1b}' | '\u{15}' => tab.typed.clear(),
                    typed if !typed.is_control() => tab.typed.push(typed),
                    _ => {}
                }
            }
            let events = tab.take_events();
            (events, tab.take_signals())
        };
        if bytes.contains(&0x03) {
            hint = Some(AgentHintChange::ClearPending);
        }
        if let Some(hint) = hint {
            self.apply_agent_hint(tab_id, hint, now_ms, hooks);
        }
        events.extend(self.apply_agent_signals(tab_id, signals, now_ms, hooks));
        for event in events {
            self.record(tab_id, event, now_ms, tab_visible, tab_focused, hooks);
        }
    }
}
