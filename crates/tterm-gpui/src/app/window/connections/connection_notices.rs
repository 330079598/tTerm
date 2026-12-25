//! The connection notices a `ready` phase earns, ported from
//! `useConnectionNotices.ts`.
//!
//! Two notices belong to a connection rather than to a pane: a shell that
//! could not integrate and fell back to a plain one, and the route a session
//! took through jump hosts. Both are non-blocking toasts, and both fire at
//! most once per session generation, so an automatic reconnect that lands in
//! the same state stays quiet.

use std::collections::HashMap;

use gpui_kit::Context;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{ShellIntegrationStatus, SshEvent};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::shell_integration::ssh::announces_shell_integration_fallback;
use tterm_ui::components::toast::ToastVariant;

use crate::app::binding::TabBinding;
use crate::app::window::Prototype;
use crate::app::window::connections::connection_progress::{
    connection_display, shell_integration_reason,
};

/// Which tab has already announced which kind of notice, in which generation.
#[derive(Default)]
pub(in crate::app::window) struct ConnectionNotices {
    /// The shell-integration fallback, per tab and generation.
    shell_integration: HashMap<String, u32>,
    /// The jump-host route, per tab and generation.
    jump_host: HashMap<String, u32>,
}

impl Prototype {
    /// Announces the notices one `ready` phase earns.
    ///
    /// `jump_notice_enabled` is the setting that turns the jump-host notice
    /// into a dialog instead of a toast; while it is on, the route belongs to
    /// `record_jump_info` and no toast is shown. Returns whether a toast was
    /// pushed, so the caller repaints the stack.
    pub(in crate::app::window) fn record_connection_notices(
        &mut self,
        binding: &TabBinding,
        session_nonce: u32,
        event: &AppEvent,
        jump_notice_enabled: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let AppEvent::Ssh(SshEvent::ConnectionProgress { tab_id, payload }) = event else {
            return false;
        };
        if payload.phase != "ready" || tab_id != binding.tab_id() {
            return false;
        }
        let shell_integration = self.announce_shell_integration_fallback(
            binding,
            session_nonce,
            &payload.shell_integration,
            cx,
        );
        let jump_host =
            !jump_notice_enabled && self.announce_jump_host_route(binding, session_nonce, cx);
        shell_integration || jump_host
    }

    /// Tells the user that shell integration did not start, when the reason is
    /// news for this connection.
    fn announce_shell_integration_fallback(
        &mut self,
        binding: &TabBinding,
        session_nonce: u32,
        status: &Option<ShellIntegrationStatus>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ShellIntegrationStatus::Unavailable { reason }) = status else {
            return false;
        };
        let connection = binding.sftp_connection();
        let choice = connection
            .as_ref()
            .and_then(|connection| connection.ssh_shell_integration);
        if !announces_shell_integration_fallback(choice, reason)
            || self.already_announced(
                &self.connection_notices.shell_integration,
                binding,
                session_nonce,
            )
        {
            return false;
        }
        self.connection_notices
            .shell_integration
            .insert(binding.tab_id().to_string(), session_nonce);
        let (title, description) = {
            let locale = self.ui.locale.read(cx);
            let display = connection.as_ref().map_or_else(
                || binding.tab_id().to_string(),
                |options| connection_display(locale, options),
            );
            let title = locale
                .translate(
                    TranslationRequest::new(keys::connection::SHELL_INTEGRATION_FALLBACK)
                        .arguments(&[("connection", ArgumentValue::Text(&display))]),
                )
                .unwrap_or_else(|_| {
                    keys::connection::SHELL_INTEGRATION_FALLBACK
                        .as_str()
                        .to_string()
                });
            (title, shell_integration_reason(locale, reason))
        };
        self.push_toast(ToastVariant::Default, title, Some(description), cx);
        true
    }

    /// Tells the user which jump hosts the session went through, once.
    fn announce_jump_host_route(
        &mut self,
        binding: &TabBinding,
        session_nonce: u32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(route) = binding
            .jump_host_route()
            .filter(|route| !route.jump_hosts.is_empty())
        else {
            return false;
        };
        if self.already_announced(&self.connection_notices.jump_host, binding, session_nonce) {
            return false;
        }
        self.connection_notices
            .jump_host
            .insert(binding.tab_id().to_string(), session_nonce);
        let count = route.jump_hosts.len();
        let (title, description) = {
            let locale = self.ui.locale.read(cx);
            let text = |key| {
                locale
                    .translate(TranslationRequest::new(key).count(count as f64))
                    .unwrap_or_else(|_| key.as_str().to_string())
            };
            (
                text(keys::connection::JUMP_HOST_TOAST_TITLE),
                text(keys::connection::JUMP_HOST_TOAST_DESCRIPTION),
            )
        };
        self.push_toast(ToastVariant::Default, title, Some(description), cx);
        true
    }

    /// Whether this tab's current generation already announced that notice.
    fn already_announced(
        &self,
        announced: &HashMap<String, u32>,
        binding: &TabBinding,
        session_nonce: u32,
    ) -> bool {
        announced.get(binding.tab_id()) == Some(&session_nonce)
    }
}
