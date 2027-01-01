//! Core session events for the prototype window.

use tterm_core::connections::profile_recents;
use tterm_core::connections::quick_connect::QuickConnection;
use tterm_core::connections::quick_connect_recents::{
    RecentQuickConnectTarget, record_recent_quick_connect_target,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::serial::SerialEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_core::ssh::store::now_unix_ms;
use tterm_core::workspace::tab_attention::TabAttentionLevel;

use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::session::Session;
use crate::locale::Locale;
use gpui_kit::Context;
use std::rc::Rc;

impl super::super::Prototype {
    /// Routes one tab-scoped event and reports whether a handler took it.
    pub(in crate::app::window) fn dispatch_tab_event(
        &mut self,
        binding: &Rc<TabBinding>,
        event: AppEvent,
        services: &AppServices,
        cx: &mut Context<Self>,
    ) -> bool {
        // A serial tab's file transfer belongs to the same panel as an SSH
        // tab's ZMODEM one, so both directions reach one transfer manager.
        if let AppEvent::Serial(SerialEvent::Transfer { tab_id, event }) = &event {
            return self.handle_serial_transfer_event(tab_id, event, cx);
        }
        // ZMODEM never reaches the pane's own model: a send request opens the
        // file picker, and every transfer update belongs to the window's
        // transfer panel, whichever tab is in sight.
        if let AppEvent::Zmodem(event) = &event {
            return self.handle_zmodem_event(event, cx);
        }
        // A local shell's directory names its tab, and the event carries the
        // generation that reported it, so a stale watcher cannot rename a
        // restarted tab.
        if self.apply_tab_cwd_event(binding, &event, cx) {
            return true;
        }
        let previous = binding.attention();
        if let Some(session_nonce) = binding.session().map(|session| session.session_nonce()) {
            // Only a ready phase can earn the jump-host notice, so the hot
            // output path does not read the configuration for every chunk.
            let notice = if matches!(
                &event,
                AppEvent::Ssh(SshEvent::ConnectionProgress { payload, .. })
                    if payload.phase == "ready"
            ) {
                let enabled = self
                    .factory
                    .config
                    .read(cx)
                    .show_jump_host_connection_info();
                let jump_prompt =
                    self.ssh_prompts
                        .record_jump_info(binding, session_nonce, &event, enabled);
                let toast =
                    self.record_connection_notices(binding, session_nonce, &event, enabled, cx);
                jump_prompt || toast
            } else {
                false
            };
            if self
                .ssh_prompts
                .record_scoped(binding.tab_id(), session_nonce, &event)
                || notice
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
        // A bell is announced and marks its tab through the notification
        // controller, which reads the style, the focus and the attention store.
        if let AppEvent::Terminal(TerminalEvent::Bell {
            tab_id,
            session_nonce: bell_nonce,
        }) = &event
            && tab_id == binding.tab_id()
            && binding
                .session()
                .is_some_and(|session| session.session_nonce() == *bell_nonce)
        {
            // A bell parsed before the user entered this tab must not leave a
            // mark on the tab now in sight. The mark is the tab's own, so it
            // stays whatever the saved bell style says.
            if !binding.is_active() {
                binding.mark_attention(TabAttentionLevel::Bell);
            }
            self.record_bell(binding.tab_id(), cx);
            return true;
        }
        let locale = self.ui.locale.read(cx);
        let serial_event = binding.is_serial()
            && crate::app::window::connections::serial::is_serial_status_event(&event);
        if !handle_event(binding, event, services, locale) {
            return false;
        }
        // The pane's IME must follow the wait, whether the tab is in sight or
        // hidden: a disconnected shell has no input path, and leaving the
        // input method enabled would let a composition hijack the press that
        // is meant to reconnect it. A local shell that ended waits for an
        // explicit restart instead, so it keeps input disabled too.
        let scoped = binding.scoped_state();
        let text_input_enabled = !scoped.waiting_for_reconnect()
            && !scoped.waiting_for_local_restart()
            && !binding.local_has_exited();
        if let Some(tab) = self.tabs.ordered().find_map(|(_, tab)| {
            tab.binding
                .as_ref()
                .is_some_and(|other| Rc::ptr_eq(other, binding))
                .then_some(tab)
        }) {
            tab.view.update(cx, |view, cx| {
                view.set_text_input_enabled(text_input_enabled, cx);
            });
        }
        // The monitor samples only a ready session, so every transition the
        // event caused reaches it here, whichever tab is in sight.
        self.sync_server_monitor_connection(binding, cx);
        // A serial bar shows the state the event left behind, and unsets its
        // line levels when the port reports new progress.
        if serial_event {
            self.notify_serial_bar(binding, cx);
        }
        // Every visible pane draws the tab's connection state in its header,
        // so a split pane behind the focused one must repaint too.
        let visible = self.visible_ids().into_iter().find_map(|id| {
            let tab = self.tabs.get(id)?;
            tab.binding
                .as_ref()
                .is_some_and(|other| Rc::ptr_eq(other, binding))
                .then_some(tab)
        });
        if let Some(tab) = visible {
            tab.view.update(cx, |view, cx| view.notify_output(cx));
            cx.notify();
        } else if binding.attention() != previous {
            cx.notify();
        }
        true
    }
}

/// Applies one tab-scoped event to the binding and its session.
///
/// `locale` renders the lines the window writes itself: the re-established
/// banner, the give-up line and the SSH closed banner.
pub(in crate::app::window) fn handle_event(
    binding: &TabBinding,
    event: AppEvent,
    services: &AppServices,
    locale: &Locale,
) -> bool {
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
            let leading_newline = needs_leading_newline(&session);
            let banner = progress_banner(binding, session_nonce, locale, &payload, leading_newline);
            binding.set_connection_progress(session_nonce, Some(payload));
            let changed = binding.set_connection_state(session_nonce, state);
            if let Some(banner) = banner {
                write_display(&session, session_nonce, &banner);
            }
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
        AppEvent::Terminal(TerminalEvent::Output {
            tab_id,
            session_nonce: output_nonce,
            text,
        }) if tab_id == target => {
            // Device bytes are stamped here, so a serial tab's cold-path
            // output gets its arrival time too; the window's own lines
            // below go through `accept_output` unstamped.
            let applied = session.accept_device_output(output_nonce, text.as_bytes());
            // The progress events can lag the stream, so the model's own
            // output decides the state too, as `ptySession.ts` does.
            let scanned = binding.record_output(output_nonce, &text);
            applied || scanned
        }
        AppEvent::Terminal(TerminalEvent::Exit { tab_id, reason }) if tab_id == target => {
            // An SSH or serial session is a connection: its pane says which
            // one closed and how to open it again, and the next key
            // reconnects it. A local shell that ran and then ended waits for
            // an explicit restart, while a start failure that never ran keeps
            // its own failed bar.
            if binding.capabilities().reconnect {
                let connection = binding
                    .sftp_connection()
                    .or_else(|| binding.network_connection())
                    .or_else(|| binding.serial_connection());
                let banner =
                    closed_banner(locale, connection.as_ref(), needs_leading_newline(&session));
                write_display(&session, session_nonce, &banner);
                binding.set_waiting_for_reconnect(session_nonce, true);
            } else {
                let never_started =
                    binding.scoped_state().start_error().is_some() && !binding.local_has_exited();
                if !never_started {
                    binding.set_local_has_exited(true);
                    binding.set_waiting_for_local_restart(session_nonce, true);
                }
            }
            binding.set_connection_state(session_nonce, exited_state(reason.as_deref()));
            // A session that ended cannot deliver its first ready afterwards.
            // Closing the tab instead drops the binding, which the manager has
            // already forgotten, so no later event can reach its claim.
            binding.clear_quick_connect_target();
            true
        }
        _ => false,
    }
}

/// The banner one progress phase writes into the terminal's own display.
///
/// Only the phases the WebView prints a line for do so: a retry that came back
/// shows the re-established banner, and a spent retry budget shows the
/// localized give-up line. The write is client-side only: `accept_output`
/// parses it into the model without sending a byte to the transport.
fn progress_banner(
    binding: &TabBinding,
    session_nonce: u32,
    locale: &Locale,
    payload: &SshConnectionProgressPayload,
    leading_newline: bool,
) -> Option<String> {
    match payload.phase.as_str() {
        "retrying" => {
            binding.set_saw_retrying_phase(session_nonce, true);
            // The session is not gone yet, so a pending reconnect wait ends.
            binding.set_waiting_for_reconnect(session_nonce, false);
            None
        }
        "ready" => {
            binding.set_waiting_for_reconnect(session_nonce, false);
            if !binding.scoped_state().saw_retrying_phase() {
                return None;
            }
            binding.set_saw_retrying_phase(session_nonce, false);
            Some(status_banner("32", &restored_text(locale), leading_newline))
        }
        "retry_exhausted" => {
            binding.set_saw_retrying_phase(session_nonce, false);
            Some(status_banner(
                "31",
                &crate::app::window::connections::connection_progress::progress_label(
                    locale, payload,
                ),
                leading_newline,
            ))
        }
        _ => None,
    }
}

/// The localized line that marks a re-established connection.
fn restored_text(locale: &Locale) -> String {
    locale
        .text(keys::connection::SESSION_RECONNECT_RESTORED)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the reconnect banner: {error}");
            keys::connection::SESSION_RECONNECT_RESTORED
                .as_str()
                .to_string()
        })
}

/// Whether a client-written banner must start on a fresh line.
///
/// A shell prompt without a trailing newline leaves the cursor mid-row, so
/// starting the banner there would append it to the prompt. A cursor already
/// at column zero is on a fresh line and needs no extra blank line above it.
fn needs_leading_newline(session: &Session) -> bool {
    session.model().snapshot().cursor().point.column != 0
}

/// A status line the window writes itself, coloured like the WebView's.
fn status_banner(color: &str, text: &str, leading_newline: bool) -> String {
    let leading = if leading_newline { "\r\n" } else { "" };
    format!("{leading}\x1b[{color}m[{text}]\x1b[0m\r\n")
}

/// The line an SSH or serial pane shows when its connection ended.
pub(in crate::app::window) fn closed_banner(
    locale: &Locale,
    connection: Option<&PtyConnectionOptions>,
    leading_newline: bool,
) -> String {
    let address = match connection {
        Some(connection) => {
            crate::app::window::connections::connection_progress::connection_display(
                locale, connection,
            )
        }
        None => locale
            .text(keys::connection::SESSION_UNKNOWN_HOST)
            .unwrap_or_else(|_| keys::connection::SESSION_UNKNOWN_HOST.as_str().to_string()),
    };
    let arguments = [("address", ArgumentValue::Text(address.as_str()))];
    let disconnected = locale
        .translate(
            TranslationRequest::new(keys::connection::SESSION_CONNECTION_DISCONNECTED)
                .arguments(&arguments),
        )
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate the disconnected banner: {error}");
            format!("{address}: connection disconnected")
        });
    let hint = super::super::session::reconnect::press_any_key_hint_for_locale(locale);
    let leading = if leading_newline { "\r\n" } else { "" };
    // The hint ends without a newline so it does not leave a blank row under
    // the cursor; a later reconnect failure adds its own leading newline.
    format!("{leading}\x1b[33m{disconnected}\x1b[0m\r\n\x1b[36m{hint}\x1b[0m")
}

/// The status a closed session leaves behind: a reason means it failed.
pub(in crate::app::window) fn exited_state(reason: Option<&str>) -> ConnectionState {
    if reason.is_some() {
        ConnectionState::Error
    } else {
        ConnectionState::Disconnected
    }
}

/// Writes client-generated text into the terminal display only.
fn write_display(session: &Session, session_nonce: u32, text: &str) {
    session.accept_output(session_nonce, text.as_bytes());
}

pub(in crate::app::window) fn connection_state(
    payload: &SshConnectionProgressPayload,
) -> ConnectionState {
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
pub(in crate::app::window) fn attempt_ended(phase: &str) -> bool {
    matches!(phase, "retrying" | "retry_exhausted")
}

/// Credits a saved profile once its own shell is ready, without blocking the
/// window. The event time is captured here so a delayed worker cannot make an
/// older use look newer.
pub(in crate::app::window) fn record_profile_use(services: &AppServices, profile_id: String) {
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
pub(in crate::app::window) fn record_quick_connect_use(
    services: &AppServices,
    connection: QuickConnection,
) {
    let used_at = now_unix_ms();
    let target = RecentQuickConnectTarget::from_connection(&connection, used_at);
    drop(services.shared.runtime.spawn_blocking(move || {
        if let Err(error) = record_recent_quick_connect_target(&target) {
            eprintln!("tterm-gpui: failed to record a recent quick connection: {error}");
        }
    }));
}
