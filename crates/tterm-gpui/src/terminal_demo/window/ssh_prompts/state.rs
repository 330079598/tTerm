//! The prompt queues themselves, independent of GPUI.
//!
//! Proxy command questions are global: any connection may ask, and a tunnel
//! can ask before the window exists, so the queue starts from the broker's
//! pending requests. A tunnel's host-key questions are global too, because a
//! tunnel is not a tab and may start on launch or from the tray menu. Host-key
//! and authentication questions of sessions belong to the session that asked,
//! so each tab keeps its own queue and a question from a background tab waits
//! until that tab is in sight.

use std::collections::{HashMap, HashSet, VecDeque};

use tterm_core::events::proxy::ProxyCommandPrompt;
use tterm_core::events::ssh::{AuthPromptPayload, SshHostKeyPromptPayload};

use crate::terminal_demo::binding::jump_route::JumpHostRouteInfo;

/// A question the backend gave a request ID, which is how an answer and an
/// expiry name it.
pub(super) trait PromptRequestId {
    /// The ID the backend answers or expires this question with.
    fn request_id(&self) -> &str;
}

impl PromptRequestId for ProxyCommandPrompt {
    fn request_id(&self) -> &str {
        &self.request_id
    }
}

impl PromptRequestId for SshHostKeyPromptPayload {
    fn request_id(&self) -> &str {
        &self.request_id
    }
}

impl PromptRequestId for AuthPromptPayload {
    fn request_id(&self) -> &str {
        &self.request_id
    }
}

/// The questions of one kind that the whole window answers, oldest first.
///
/// Proxy commands and tunnels are not tabs, so their questions are answered
/// wherever the user is instead of waiting for a tab to come into sight.
#[derive(Debug)]
pub(super) struct GlobalPromptQueue<T> {
    prompts: VecDeque<T>,
}

impl<T> Default for GlobalPromptQueue<T> {
    fn default() -> Self {
        Self {
            prompts: VecDeque::new(),
        }
    }
}

impl<T: PromptRequestId> GlobalPromptQueue<T> {
    /// Queues a question unless the same request is already waiting, which is
    /// what a hydrating event and its broker entry would otherwise both add.
    pub(super) fn enqueue(&mut self, prompt: T) -> bool {
        if self
            .prompts
            .iter()
            .any(|queued| queued.request_id() == prompt.request_id())
        {
            return false;
        }
        self.prompts.push_back(prompt);
        true
    }

    /// Adds the questions the broker was already waiting on, in its order.
    pub(super) fn hydrate(&mut self, prompts: impl IntoIterator<Item = T>) {
        for prompt in prompts {
            self.enqueue(prompt);
        }
    }

    /// Drops the question with this request ID, because the backend stopped
    /// waiting for it or the user answered it.
    pub(super) fn expire(&mut self, request_id: &str) -> bool {
        let before = self.prompts.len();
        self.prompts
            .retain(|queued| queued.request_id() != request_id);
        self.prompts.len() != before
    }

    /// The question the dialog shows.
    pub(super) fn front(&self) -> Option<&T> {
        self.prompts.front()
    }
}

/// The proxy command questions waiting for an answer, oldest first.
pub(super) type ProxyCommandQueue = GlobalPromptQueue<ProxyCommandPrompt>;

/// The host-key questions every tunnel shares, oldest first.
pub(super) type TunnelHostKeyQueue = GlobalPromptQueue<SshHostKeyPromptPayload>;

/// The questions one tab's session is waiting on.
#[derive(Debug)]
pub(super) struct TabPromptQueue<T> {
    /// The session generation each tab is on, so a question from an older one
    /// is never shown to the restarted session.
    sessions: HashMap<String, u32>,
    prompts: HashMap<String, Vec<T>>,
}

impl<T> Default for TabPromptQueue<T> {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            prompts: HashMap::new(),
        }
    }
}

impl<T: PromptRequestId> TabPromptQueue<T> {
    /// Records the tab's session generation, dropping what an older generation
    /// left queued. The window reports this for every tab event, because a
    /// session can end without a pending question to carry the news.
    pub(super) fn observe_session(&mut self, tab_id: &str, session_nonce: u32) -> bool {
        match self.sessions.get_mut(tab_id) {
            Some(current) if *current == session_nonce => false,
            Some(current) => {
                *current = session_nonce;
                self.prompts.remove(tab_id).is_some()
            }
            None => {
                self.sessions.insert(tab_id.to_string(), session_nonce);
                false
            }
        }
    }

    /// Queues a question for the tab's current session.
    pub(super) fn enqueue(&mut self, tab_id: &str, session_nonce: u32, prompt: T) -> bool {
        let restarted = self.observe_session(tab_id, session_nonce);
        let prompts = self.prompts.entry(tab_id.to_string()).or_default();
        if prompts
            .iter()
            .any(|queued| queued.request_id() == prompt.request_id())
        {
            return restarted;
        }
        prompts.push(prompt);
        true
    }

    /// Drops one question, because it was answered or the backend gave up.
    pub(super) fn expire(&mut self, tab_id: &str, request_id: &str) -> bool {
        let Some(prompts) = self.prompts.get_mut(tab_id) else {
            return false;
        };
        let before = prompts.len();
        prompts.retain(|queued| queued.request_id() != request_id);
        prompts.len() != before
    }

    /// Forgets everything the tab asked, for a closed tab.
    pub(super) fn clear(&mut self, tab_id: &str) -> bool {
        let session = self.sessions.remove(tab_id).is_some();
        let prompts = self.prompts.remove(tab_id).is_some();
        session || prompts
    }

    /// The question this tab shows next, in the order its session asked.
    pub(super) fn active(&self, tab_id: &str) -> Option<&T> {
        self.prompts.get(tab_id).and_then(|prompts| prompts.first())
    }
}

/// The jump-host route notice waiting for one tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::terminal_demo::window) struct JumpHostInfoPrompt {
    /// The target and hops the session dialed.
    pub(in crate::terminal_demo::window) route: JumpHostRouteInfo,
    /// Whether the user asked for no more notices before closing.
    pub(in crate::terminal_demo::window) dont_show_again: bool,
}

/// The jump-host route notices waiting for their tabs, one per session
/// generation.
#[derive(Debug, Default)]
pub(super) struct JumpHostInfoQueue {
    /// The session generation each tab is on, so a restarted session shows
    /// its own route once instead of keeping the notice of the old one.
    sessions: HashMap<String, u32>,
    /// The generations that already showed their notice, including the ones
    /// the user closed, so a repeated ready never opens it again.
    shown: HashSet<String>,
    prompts: HashMap<String, JumpHostInfoPrompt>,
}

impl JumpHostInfoQueue {
    /// Records the tab's session generation, dropping a notice the old one
    /// left open and allowing the new one its own.
    pub(super) fn observe_session(&mut self, tab_id: &str, session_nonce: u32) -> bool {
        match self.sessions.get_mut(tab_id) {
            Some(current) if *current == session_nonce => false,
            Some(current) => {
                *current = session_nonce;
                let prompt = self.prompts.remove(tab_id).is_some();
                self.shown.remove(tab_id);
                prompt
            }
            None => {
                self.sessions.insert(tab_id.to_string(), session_nonce);
                false
            }
        }
    }

    /// Queues the tab's route notice for this generation, once.
    pub(super) fn show(
        &mut self,
        tab_id: &str,
        session_nonce: u32,
        route: JumpHostRouteInfo,
    ) -> bool {
        let restarted = self.observe_session(tab_id, session_nonce);
        if self.prompts.contains_key(tab_id) || !self.shown.insert(tab_id.to_string()) {
            return restarted;
        }
        self.prompts.insert(
            tab_id.to_string(),
            JumpHostInfoPrompt {
                route,
                dont_show_again: false,
            },
        );
        true
    }

    /// The notice the tab shows, if one is waiting.
    pub(super) fn active(&self, tab_id: &str) -> Option<&JumpHostInfoPrompt> {
        self.prompts.get(tab_id)
    }

    /// The notice the tab shows, for a change the user made to it.
    pub(super) fn active_mut(&mut self, tab_id: &str) -> Option<&mut JumpHostInfoPrompt> {
        self.prompts.get_mut(tab_id)
    }

    /// Takes the notice the user closed, keeping the generation marked so a
    /// repeated ready does not show it again.
    pub(super) fn take(&mut self, tab_id: &str) -> Option<JumpHostInfoPrompt> {
        self.prompts.remove(tab_id)
    }

    /// Forgets everything the tab asked, for a closed tab.
    pub(super) fn clear(&mut self, tab_id: &str) -> bool {
        let session = self.sessions.remove(tab_id).is_some();
        self.shown.remove(tab_id);
        let prompt = self.prompts.remove(tab_id).is_some();
        session || prompt
    }
}
