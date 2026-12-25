//! The workspace's proxy-command, host-key, authentication and jump-host
//! question queues.
//!
//! The dialogs live here with the queues they answer, because a connection, a
//! tunnel or the file manager may ask for one. Proxy questions and a tunnel's
//! host-key questions are global; the host-key and authentication questions of
//! sessions are queued per tab, and a jump-host notice belongs to the tab whose
//! session went through those hosts. The tab-scoped queues drop a tab's
//! questions when its session ends, its tab closes or its session generation
//! changes.

pub(crate) mod auth;
pub(crate) mod host_key;
pub(crate) mod jump_info;
mod proxy_command;
mod state;
#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{AnyElement, App, Context, FocusHandle, Window};
use tterm_core::events::AppEvent;
use tterm_core::events::proxy::{ProxyCommandPrompt, ProxyEvent};
use tterm_core::events::ssh::{AuthPromptPayload, SshEvent, SshHostKeyPromptPayload};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::translate::TranslationRequest;
use tterm_core::prompts::PromptBroker;
use tterm_core::proxy::approval::pending_proxy_command_prompts_service;
use tterm_core::tunnel::runtime::TUNNEL_EVENT_TAB_ID;

use self::state::JumpHostInfoPrompt;
use crate::app::binding::TabBinding;
use crate::app::window::Prototype;

/// Every question the window is holding for an answer.
pub(in crate::app::window) struct SshPromptState {
    prompts: Arc<PromptBroker>,
    proxy: state::ProxyCommandQueue,
    host_key: state::TabPromptQueue<SshHostKeyPromptPayload>,
    /// A tunnel is not a tab, so its questions wait here for the whole window.
    tunnel_host_key: state::TunnelHostKeyQueue,
    auth: state::TabPromptQueue<AuthPromptPayload>,
    jump_info: state::JumpHostInfoQueue,
    pub(in crate::app::window) modal: proxy_command::ProxyCommandModal,
    pub(in crate::app::window) host_key_modal: host_key::HostKeyModal,
    pub(in crate::app::window) auth_modal: auth::AuthModal,
    pub(in crate::app::window) jump_info_modal: jump_info::JumpInfoModal,
}

impl SshPromptState {
    /// Starts the proxy queue from the questions the broker already waits on,
    /// because a tunnel that starts with the app can ask before the window
    /// exists.
    pub(in crate::app::window) fn new(
        prompts: Arc<PromptBroker>,
        cx: &mut Context<Prototype>,
    ) -> Self {
        let mut proxy = state::ProxyCommandQueue::default();
        proxy.hydrate(pending_proxy_command_prompts_service(Arc::clone(&prompts)));
        Self {
            proxy,
            host_key: state::TabPromptQueue::default(),
            tunnel_host_key: state::TunnelHostKeyQueue::default(),
            auth: state::TabPromptQueue::default(),
            jump_info: state::JumpHostInfoQueue::default(),
            modal: proxy_command::ProxyCommandModal::new(cx),
            host_key_modal: host_key::HostKeyModal::new(cx),
            auth_modal: auth::AuthModal::new(cx),
            jump_info_modal: jump_info::JumpInfoModal::new(cx),
            prompts,
        }
    }

    /// The broker an answered question is replied through.
    pub(in crate::app::window) fn broker(&self) -> Arc<PromptBroker> {
        Arc::clone(&self.prompts)
    }

    /// Records a proxy question or its expiry. Proxy questions are global, so
    /// they are recorded before the window decides whether the event names a
    /// tab.
    pub(in crate::app::window) fn record_proxy(&mut self, event: &AppEvent) -> bool {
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

    /// Records one of the host-key questions every tunnel shares. They are
    /// recorded before the window looks for the tab that asked, because no
    /// tab owns them.
    pub(in crate::app::window) fn record_tunnel_host_key(&mut self, event: &AppEvent) -> bool {
        match event {
            AppEvent::Ssh(SshEvent::HostKeyPrompt { tab_id, payload })
                if tab_id == TUNNEL_EVENT_TAB_ID =>
            {
                self.tunnel_host_key.enqueue(payload.clone())
            }
            AppEvent::Ssh(SshEvent::HostKeyPromptExpired { tab_id, request_id })
                if tab_id == TUNNEL_EVENT_TAB_ID =>
            {
                self.tunnel_host_key.expire(request_id)
            }
            _ => false,
        }
    }

    /// Records a question that belongs to one tab, plus the tab's session
    /// generation and the end of that session. Returns whether the tab's
    /// questions changed.
    pub(in crate::app::window) fn record_scoped(
        &mut self,
        tab_id: &str,
        session_nonce: u32,
        event: &AppEvent,
    ) -> bool {
        // A restarted session cannot answer what the previous one asked, so
        // the generation is observed for every event, not only for questions.
        let restarted = self.host_key.observe_session(tab_id, session_nonce);
        let restarted = self.auth.observe_session(tab_id, session_nonce) || restarted;
        let restarted = self.jump_info.observe_session(tab_id, session_nonce) || restarted;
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

    /// Records the jump-host notice a tab's first ready phase earns.
    ///
    /// Only a genuine first ready of its session generation shows the route,
    /// and only while the setting asks for it. A tab without jump hosts has
    /// no route to describe.
    pub(in crate::app::window) fn record_jump_info(
        &mut self,
        binding: &TabBinding,
        session_nonce: u32,
        event: &AppEvent,
        enabled: bool,
    ) -> bool {
        let AppEvent::Ssh(SshEvent::ConnectionProgress { tab_id, payload }) = event else {
            return false;
        };
        if !enabled || payload.phase != "ready" || tab_id != binding.tab_id() {
            return false;
        }
        let Some(route) = binding
            .jump_host_route()
            .filter(|route| !route.jump_hosts.is_empty())
        else {
            return false;
        };
        self.jump_info.show(tab_id, session_nonce, route)
    }

    /// Forgets every question the tab asked, because the tab closed.
    pub(in crate::app::window) fn clear_tab(&mut self, tab_id: &str) -> bool {
        let host_key = self.host_key.clear(tab_id);
        let auth = self.auth.clear(tab_id);
        let jump_info = self.jump_info.clear(tab_id);
        host_key || auth || jump_info
    }

    /// The proxy question the dialog shows, if one is waiting.
    pub(in crate::app::window) fn proxy_prompt(&self) -> Option<&ProxyCommandPrompt> {
        self.proxy.front()
    }

    /// Forgets the proxy question the user answered, so the next one shows.
    pub(in crate::app::window) fn take_proxy(&mut self, request_id: &str) -> bool {
        self.proxy.expire(request_id)
    }

    /// The host-key question the tab shows next.
    pub(in crate::app::window) fn active_host_key(
        &self,
        tab_id: &str,
    ) -> Option<&SshHostKeyPromptPayload> {
        self.host_key.active(tab_id)
    }

    /// The tunnel host-key question the window shows next.
    pub(in crate::app::window) fn active_tunnel_host_key(
        &self,
    ) -> Option<&SshHostKeyPromptPayload> {
        self.tunnel_host_key.front()
    }

    /// Drops one tunnel host-key question, because it was answered or gave up.
    pub(in crate::app::window) fn expire_tunnel_host_key(&mut self, request_id: &str) -> bool {
        self.tunnel_host_key.expire(request_id)
    }

    /// The authentication question the tab shows next.
    pub(in crate::app::window) fn active_auth(&self, tab_id: &str) -> Option<&AuthPromptPayload> {
        self.auth.active(tab_id)
    }

    /// Drops one host-key question, because it was answered or gave up.
    pub(in crate::app::window) fn expire_host_key(
        &mut self,
        tab_id: &str,
        request_id: &str,
    ) -> bool {
        self.host_key.expire(tab_id, request_id)
    }

    /// Drops one authentication question, because it was answered or gave up.
    pub(in crate::app::window) fn expire_auth(&mut self, tab_id: &str, request_id: &str) -> bool {
        self.auth.expire(tab_id, request_id)
    }

    /// The jump-host notice the tab shows, if one is waiting.
    pub(in crate::app::window) fn active_jump_info(
        &self,
        tab_id: &str,
    ) -> Option<&JumpHostInfoPrompt> {
        self.jump_info.active(tab_id)
    }

    /// Takes the jump-host notice the user closed.
    pub(in crate::app::window) fn take_jump_info(
        &mut self,
        tab_id: &str,
    ) -> Option<JumpHostInfoPrompt> {
        self.jump_info.take(tab_id)
    }

    /// Sets whether closing the notice also turns it off.
    pub(in crate::app::window) fn set_jump_info_dont_show_again(
        &mut self,
        tab_id: &str,
        checked: bool,
    ) -> bool {
        let Some(prompt) = self.jump_info.active_mut(tab_id) else {
            return false;
        };
        prompt.dont_show_again = checked;
        true
    }
}

impl Prototype {
    /// The highest-priority SSH question for the tab in sight.
    ///
    /// Proxy commands sit above everything, then a tunnel's host-key question,
    /// then a tab's host-key question, then the server's authentication
    /// prompts, then the jump-host notice. The tunnel dialog is rendered by the
    /// window itself, so while one is waiting nothing tab-scoped is shown. The
    /// settings and tunnel pages cover the workspace, so their questions wait
    /// until the workspace is in sight again.
    pub(crate) fn ssh_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.settings_is_open()
            || self.tunnel_page_is_open()
            || self.background_modal_active()
            || self.ssh_prompts.proxy_prompt().is_some()
            || self.ssh_prompts.active_tunnel_host_key().is_some()
        {
            return None;
        }
        let Some(binding) = self.active_tab_binding() else {
            self.dismiss_host_key_prompt(window, cx);
            self.dismiss_auth_prompt(window, cx);
            self.dismiss_jump_info_prompt(window, cx);
            return None;
        };
        let tab_id = binding.tab_id().to_string();
        if self.ssh_prompts.active_host_key(&tab_id).is_some() {
            self.dismiss_auth_prompt(window, cx);
            self.dismiss_jump_info_prompt(window, cx);
            return self.host_key_prompt(&binding, window, cx);
        }
        if self.ssh_prompts.active_auth(&tab_id).is_some() {
            self.dismiss_host_key_prompt(window, cx);
            self.dismiss_jump_info_prompt(window, cx);
            return self.auth_prompt(&binding, window, cx);
        }
        if self.ssh_prompts.active_jump_info(&tab_id).is_some() {
            self.dismiss_host_key_prompt(window, cx);
            self.dismiss_auth_prompt(window, cx);
            return self.jump_info_prompt(&binding, window, cx);
        }
        self.dismiss_host_key_prompt(window, cx);
        self.dismiss_auth_prompt(window, cx);
        self.dismiss_jump_info_prompt(window, cx);
        None
    }

    /// The binding of the tab in sight, when it runs a session.
    pub(in crate::app::window) fn active_tab_binding(&self) -> Option<Rc<TabBinding>> {
        self.tabs.active().binding.clone()
    }

    /// Gives the keyboard back after a prompt.
    ///
    /// A prompt captures the focus that was in place when it opened. If the
    /// tab in sight changed while the prompt was open, that handle belongs
    /// to a tab the user is no longer looking at, so the active view wins
    /// instead.
    pub(in crate::app::window) fn restore_prompt_focus(
        &self,
        restore: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.tabs.active().view.read(cx).focus_handle();
        match restore {
            Some(focus) if focus == active => focus.focus(window, cx),
            _ => self.focus_active_view(window, cx),
        }
    }

    /// Gives the keyboard back to the terminal of the tab in sight.
    pub(in crate::app::window) fn focus_active_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .focus(window, cx);
    }

    /// Translates one SSH prompt text, falling back to its catalogue key.
    pub(in crate::app::window) fn ssh_prompt_text(
        &self,
        request: TranslationRequest<'_>,
        cx: &App,
    ) -> String {
        self.ui
            .locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate an SSH prompt: {error}");
                request.key.as_str().to_string()
            })
    }
}
