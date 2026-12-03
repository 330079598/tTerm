//! The workspace's proxy-command, host-key and authentication question queues.
//!
//! The proxy-command dialog lives here with the queues it answers, because a
//! connection, a tunnel or the file manager may ask for one. Host-key and
//! authentication questions are queued per tab and rendered by the tab's own
//! prompt controls (P4-04b); the queues already drop a tab's questions when
//! its session ends, its tab closes or its session generation changes.

mod proxy_command;
mod state;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui_kit::Context;
use tterm_core::events::AppEvent;
use tterm_core::events::proxy::{ProxyCommandPrompt, ProxyEvent};
use tterm_core::events::ssh::{AuthPromptPayload, SshEvent, SshHostKeyPromptPayload};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::prompts::PromptBroker;
use tterm_core::proxy::approval::pending_proxy_command_prompts_service;

use super::Prototype;

/// Every question the window is holding for an answer.
pub(super) struct SshPromptState {
    proxy: state::ProxyCommandQueue,
    host_key: state::TabPromptQueue<SshHostKeyPromptPayload>,
    auth: state::TabPromptQueue<AuthPromptPayload>,
    pub(super) modal: proxy_command::ProxyCommandModal,
}

impl SshPromptState {
    /// Starts the proxy queue from the questions the broker already waits on,
    /// because a tunnel that starts with the app can ask before the window
    /// exists.
    pub(super) fn new(prompts: Arc<PromptBroker>, cx: &mut Context<Prototype>) -> Self {
        let mut proxy = state::ProxyCommandQueue::default();
        proxy.hydrate(pending_proxy_command_prompts_service(prompts));
        Self {
            proxy,
            host_key: state::TabPromptQueue::default(),
            auth: state::TabPromptQueue::default(),
            modal: proxy_command::ProxyCommandModal::new(cx),
        }
    }

    /// Records a proxy question or its expiry. Proxy questions are global, so
    /// they are recorded before the window decides whether the event names a
    /// tab.
    pub(super) fn record_proxy(&mut self, event: &AppEvent) -> bool {
        match event {
            AppEvent::Proxy(ProxyEvent::CommandPrompt(prompt)) => {
                self.proxy.enqueue(prompt.clone())
            }
            AppEvent::Proxy(ProxyEvent::CommandPromptExpired(request_id)) => {
                self.proxy.expire(request_id)
            }
            _ => false,
        }
    }

    /// Records a question that belongs to one tab, plus the tab's session
    /// generation and the end of that session. Returns whether the tab's
    /// questions changed.
    pub(super) fn record_scoped(
        &mut self,
        tab_id: &str,
        session_nonce: u32,
        event: &AppEvent,
    ) -> bool {
        // A restarted session cannot answer what the previous one asked, so
        // the generation is observed for every event, not only for questions.
        let restarted = self.host_key.observe_session(tab_id, session_nonce);
        let restarted = self.auth.observe_session(tab_id, session_nonce) || restarted;
        let changed = match event {
            AppEvent::Ssh(SshEvent::HostKeyPrompt {
                tab_id: event_tab,
                payload,
            }) if event_tab == tab_id => {
                self.host_key
                    .enqueue(tab_id, session_nonce, payload.clone())
            }
            AppEvent::Ssh(SshEvent::HostKeyPromptExpired {
                tab_id: event_tab,
                request_id,
            }) if event_tab == tab_id => self.host_key.expire(tab_id, request_id),
            AppEvent::Ssh(SshEvent::AuthPrompt {
                tab_id: event_tab,
                payload,
            }) if event_tab == tab_id => self.auth.enqueue(tab_id, session_nonce, payload.clone()),
            AppEvent::Ssh(SshEvent::AuthPromptExpired {
                tab_id: event_tab,
                request_id,
            }) if event_tab == tab_id => self.auth.expire(tab_id, request_id),
            AppEvent::Terminal(TerminalEvent::Exit {
                tab_id: event_tab, ..
            }) if event_tab == tab_id => self.clear_tab(tab_id),
            _ => false,
        };
        changed || restarted
    }

    /// Forgets every question the tab asked, because the tab closed.
    pub(super) fn clear_tab(&mut self, tab_id: &str) -> bool {
        let host_key = self.host_key.clear(tab_id);
        let auth = self.auth.clear(tab_id);
        host_key || auth
    }

    /// The proxy question the dialog shows, if one is waiting.
    pub(super) fn proxy_prompt(&self) -> Option<&ProxyCommandPrompt> {
        self.proxy.front()
    }

    /// Forgets the proxy question the user answered, so the next one shows.
    pub(super) fn take_proxy(&mut self, request_id: &str) -> bool {
        self.proxy.expire(request_id)
    }

    /// The host-key question the tab shows next.
    #[cfg(test)]
    pub(super) fn active_host_key(&self, tab_id: &str) -> Option<&SshHostKeyPromptPayload> {
        self.host_key.active(tab_id)
    }

    /// The authentication question the tab shows next.
    #[cfg(test)]
    pub(super) fn active_auth(&self, tab_id: &str) -> Option<&AuthPromptPayload> {
        self.auth.active(tab_id)
    }
}
