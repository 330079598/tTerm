//! Core session events for the prototype window.

use tterm_core::connections::profile_recents;
use tterm_core::connections::quick_connect::QuickConnection;
use tterm_core::connections::quick_connect_recents::{
    RecentQuickConnectTarget, record_recent_quick_connect_target,
};
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::services::AppServices;
use tterm_core::ssh::store::now_unix_ms;
use tterm_core::workspace::tab_attention::TabAttentionLevel;

use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::binding::scoped::ConnectionState;
use gpui_kit::Context;
use std::rc::Rc;

impl super::Prototype {
    pub(super) fn dispatch_tab_event(
        &mut self,
        binding: &Rc<TabBinding>,
        event: AppEvent,
        services: &AppServices,
        cx: &mut Context<Self>,
    ) {
        let previous = binding.attention();
        if let Some(session_nonce) = binding.session().map(|session| session.session_nonce()) {
            // Only a ready phase can earn the jump-host notice, so the hot
            // output path does not read the configuration for every chunk.
            let jump_changed = if matches!(
                &event,
                AppEvent::Ssh(SshEvent::ConnectionProgress { payload, .. })
                    if payload.phase == "ready"
            ) {
                let enabled = self
                    .factory
                    .config
                    .read(cx)
                    .show_jump_host_connection_info();
                self.ssh_prompts
                    .record_jump_info(binding, session_nonce, &event, enabled)
            } else {
                false
            };
            if self
                .ssh_prompts
                .record_scoped(binding.tab_id(), session_nonce, &event)
                || jump_changed
            {
                cx.notify();
            }
        }
        // A secret prompt must not take the keystrokes that answer it into the
        // broadcast targets, so a live source stops before the user types.
        if let AppEvent::Ssh(SshEvent::AuthPrompt { payload, .. }) = &event
            && payload.prompts.iter().any(|field| !field.echo)
        {
            self.stop_broadcast_for_secret_prompt(binding.tab_id(), cx);
        }
        if !handle_event(binding, event, services) {
            return;
        }
        if binding.is_active() {
            if let Some(tab) = self
                .visible_ids()
                .into_iter()
                .filter_map(|id| self.tabs.get(id))
                .find(|tab| {
                    tab.binding
                        .as_ref()
                        .is_some_and(|other| Rc::ptr_eq(other, binding))
                })
            {
                tab.view.update(cx, |view, cx| view.notify_output(cx));
            }
            cx.notify();
        } else if binding.attention() != previous {
            cx.notify();
        }
    }
}

pub(super) fn handle_event(binding: &TabBinding, event: AppEvent, services: &AppServices) -> bool {
    let Some(session) = binding.session() else {
        return false;
    };
    let session_nonce = session.session_nonce();
    let target = binding.tab_id();
    match event {
        AppEvent::Ssh(SshEvent::HostKeyPrompt { tab_id, payload }) if tab_id == target => {
            binding.set_host_key_prompt(session_nonce, Some(payload));
            true
        }
        AppEvent::Ssh(SshEvent::HostKeyPromptExpired { tab_id, request_id })
            if tab_id == target =>
        {
            let current = binding
                .scoped_state()
                .host_key_prompt()
                .is_some_and(|prompt| prompt.request_id == request_id);
            if !current {
                return false;
            }
            binding.set_host_key_prompt(session_nonce, None);
            true
        }
        AppEvent::Ssh(SshEvent::AuthPrompt { tab_id, .. }) if tab_id == target => true,
        AppEvent::Ssh(SshEvent::AuthPromptExpired { tab_id, .. }) if tab_id == target => true,
        AppEvent::Ssh(SshEvent::ConnectionProgress { tab_id, payload }) if tab_id == target => {
            let state = connection_state(&payload);
            let ready = payload.phase == "ready";
            let ended = attempt_ended(&payload.phase);
            binding.set_connection_progress(session_nonce, Some(payload));
            let changed = binding.set_connection_state(session_nonce, state);
            // Only a real ready phase counts, and taking the target claims the
            // one transition that may record it. A failure, an automatic
            // retry, an ended session, a restored tab, a saved profile and a
            // repeated or reconnected ready therefore write nothing.
            if ready
                && let Some(connection) = binding.take_quick_connect_target()
                && binding.saved_profile_id().is_none()
            {
                record_quick_connect_use(services, connection);
            } else if ended {
                binding.clear_quick_connect_target();
            }
            if changed
                && state == ConnectionState::Connected
                && let Some(profile_id) = binding.saved_profile_id()
            {
                record_profile_use(services, profile_id);
            }
            true
        }
        AppEvent::Terminal(TerminalEvent::Bell {
            tab_id,
            session_nonce: bell_nonce,
        }) if tab_id == target && bell_nonce == session_nonce => {
            // A bell parsed before the user entered this tab must not leave a
            // mark on the tab now in sight.
            if binding.is_active() {
                return false;
            }
            binding.mark_attention(TabAttentionLevel::Bell);
            true
        }
        AppEvent::Terminal(TerminalEvent::Output {
            tab_id,
            session_nonce: output_nonce,
            text,
        }) if tab_id == target => session.accept_output(output_nonce, text.as_bytes()),
        AppEvent::Terminal(TerminalEvent::Exit { tab_id, .. }) if tab_id == target => {
            binding.set_connection_state(session_nonce, ConnectionState::Disconnected);
            // A session that ended cannot deliver its first ready afterwards.
            // Closing the tab instead drops the binding, which the manager has
            // already forgotten, so no later event can reach its claim.
            binding.clear_quick_connect_target();
            true
        }
        _ => false,
    }
}

pub(super) fn connection_state(payload: &SshConnectionProgressPayload) -> ConnectionState {
    match payload.phase.as_str() {
        "ready" => ConnectionState::Connected,
        "retrying" | "serial_waiting" => ConnectionState::Reconnecting,
        "failed" | "retry_exhausted" => ConnectionState::Error,
        _ => ConnectionState::Connecting,
    }
}

/// Whether a progress phase ends the explicit attempt that owns a quick-connect
/// claim before that attempt's own ready.
///
/// The core reports `retrying` when the supervisor starts an automatic
/// reconnect and `retry_exhausted` when the budget is spent, and those are the
/// only failure phases an SSH tab produces. `failed` appears only in the
/// frontend state mapping above: no producer emits it, so it cannot be the
/// condition here. Every other phase is ordinary progress (`connecting`,
/// `proxy_connecting`, `target_*`, `jump_*`, host-key checks) and keeps the
/// claim for the ready that follows.
pub(super) fn attempt_ended(phase: &str) -> bool {
    matches!(phase, "retrying" | "retry_exhausted")
}

/// Credits a saved profile once its own shell is ready, without blocking the
/// window. The event time is captured here so a delayed worker cannot make an
/// older use look newer.
pub(super) fn record_profile_use(services: &AppServices, profile_id: String) {
    let used_at = now_unix_ms();
    drop(services.shared.runtime.spawn_blocking(move || {
        if let Err(error) = profile_recents::record_recent_profile(&profile_id, used_at) {
            eprintln!("tterm-gpui: failed to record a recent saved connection: {error}");
        }
    }));
}

/// Records a temporary target once its own shell is ready, without blocking
/// the window. Only the endpoint and jump endpoints leave the process: the
/// store drops key paths, passwords and authentication methods, and the error
/// names an endpoint, never a credential.
pub(super) fn record_quick_connect_use(services: &AppServices, connection: QuickConnection) {
    let used_at = now_unix_ms();
    let target = RecentQuickConnectTarget::from_connection(&connection, used_at);
    drop(services.shared.runtime.spawn_blocking(move || {
        if let Err(error) = record_recent_quick_connect_target(&target) {
            eprintln!("tterm-gpui: failed to record a recent quick connection: {error}");
        }
    }));
}
