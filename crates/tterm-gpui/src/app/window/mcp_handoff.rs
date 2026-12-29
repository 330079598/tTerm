//! The window thread's execution of typed MCP UI handoff actions.
//!
//! Actions prepare their profile launch and policy off this thread. Here they
//! only touch the live window: opening tabs, staging a guarded draft, opening
//! the SFTP drawer or monitor, focusing a tab, and attributing the action to
//! the self-reported client in a toast and, for a background window, a system
//! notification.

use gpui_kit::{App, Context, FocusHandle, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::notification::{self, NotificationRequest};
use tterm_ui::components::toast::ToastVariant;

use super::Prototype;
use crate::app::injection::{InjectionPayload, InjectionScope};
use crate::locale::Locale;
use crate::mcp::indicator::safe_display;
use crate::mcp::pump::{HandoffTarget, UiHandoffAction, UiHandoffOutcome, UiHandoffRequest};

/// What one successful handoff tells the user about the action taken.
enum HandoffPresentation {
    OpenSession { host_name: String },
    StageCommand { target: String },
    OpenSftpPath { host_name: String },
    FocusSession,
    OpenMonitor { host_name: String },
}

impl Prototype {
    /// Performs one typed UI handoff action on the window thread.
    pub(in crate::app::window) fn perform_mcp_handoff(
        &mut self,
        request: UiHandoffRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<UiHandoffOutcome, String> {
        let was_active = window.is_window_active();
        let previous_focus = (!was_active).then(|| window.focused(cx)).flatten();
        let is_focus = matches!(&request.action, UiHandoffAction::FocusSession { .. });
        let result = (|| -> Result<(UiHandoffOutcome, Option<HandoffPresentation>), String> {
            match request.action {
                UiHandoffAction::OpenSession { launch, host_name } => {
                    let index = self
                        .open_saved_profile_launch(*launch, window, cx)
                        .ok_or_else(|| {
                            "The saved connection could not open a new tab.".to_string()
                        })?;
                    let session_id = self.handoff_session_id(index)?;
                    Ok((
                        UiHandoffOutcome { session_id },
                        Some(HandoffPresentation::OpenSession { host_name }),
                    ))
                }
                UiHandoffAction::StageCommand {
                    target,
                    command,
                    target_label,
                } => {
                    let (index, session_id) = self.resolve_handoff_target(target, window, cx)?;
                    self.select_tab(index, window, cx);
                    self.sync_command_tools(cx);
                    let focus = window.is_window_active();
                    let composer = self.ui.command_tools.composer.clone();
                    composer.update(cx, |composer, cx| {
                        composer.stage_mcp_draft(command, focus, window, cx)
                    })?;
                    let target = target_label.unwrap_or_else(|| session_id.clone());
                    Ok((
                        UiHandoffOutcome { session_id },
                        Some(HandoffPresentation::StageCommand { target }),
                    ))
                }
                UiHandoffAction::OpenSftpPath {
                    target,
                    path,
                    host_name,
                } => {
                    let (index, session_id) = self.resolve_handoff_target(target, window, cx)?;
                    self.select_tab(index, window, cx);
                    let connection = self
                        .tabs
                        .get(index)
                        .and_then(|tab| tab.binding.as_ref())
                        .and_then(|binding| binding.sftp_connection())
                        .ok_or_else(|| "The target session does not support SFTP.".to_string())?;
                    let drawer = self.ui.sftp_drawer.clone().ok_or_else(|| {
                        "The SFTP drawer is not available in this window.".to_string()
                    })?;
                    let focus_drawer = window.is_window_active();
                    drawer.update(cx, |drawer, cx| {
                        drawer.open_at_path(
                            session_id.clone(),
                            connection,
                            path,
                            focus_drawer,
                            window,
                            cx,
                        )
                    })?;
                    Ok((
                        UiHandoffOutcome { session_id },
                        Some(HandoffPresentation::OpenSftpPath { host_name }),
                    ))
                }
                UiHandoffAction::FocusSession { tab_id } => {
                    let index = self.tab_index_for(&tab_id).ok_or_else(|| {
                        format!("The target session \"{tab_id}\" is no longer open.")
                    })?;
                    self.select_tab(index, window, cx);
                    self.focus_active_pane(window, cx);
                    #[cfg(target_os = "macos")]
                    cx.activate(true);
                    window.activate_window();
                    let session_id = self.handoff_session_id(index)?;
                    Ok((
                        UiHandoffOutcome { session_id },
                        Some(HandoffPresentation::FocusSession),
                    ))
                }
                UiHandoffAction::OpenMonitor { target, host_name } => {
                    let (index, session_id) = self.resolve_handoff_target(target, window, cx)?;
                    self.select_tab(index, window, cx);
                    if self.show_server_monitor(index, cx) {
                        Ok((
                            UiHandoffOutcome { session_id },
                            Some(HandoffPresentation::OpenMonitor { host_name }),
                        ))
                    } else {
                        Err("The server monitor is not available for this session.".to_string())
                    }
                }
                UiHandoffAction::SendToSession {
                    tab_id,
                    session_nonce,
                    text,
                } => {
                    let index = self.tab_index_for(&tab_id).ok_or_else(|| {
                        "The target session is no longer open, so no text was typed.".to_string()
                    })?;
                    let binding = self
                        .tabs
                        .get(index)
                        .and_then(|tab| tab.binding.as_ref())
                        .ok_or_else(|| {
                            "The target session is no longer open, so no text was typed."
                                .to_string()
                        })?;
                    let current_nonce = binding
                        .session()
                        .map(|session| u64::from(session.session_nonce()));
                    if current_nonce != session_nonce {
                        return Err(
                            "The tab's session changed after approval, so no text was typed."
                                .to_string(),
                        );
                    }
                    binding.inject_input(
                        InjectionPayload::InsertText(&text),
                        InjectionScope::LocalOnly,
                    )?;
                    Ok((UiHandoffOutcome { session_id: tab_id }, None))
                }
            }
        })();
        if !was_active && !is_focus {
            restore_handoff_focus(previous_focus, window, cx);
        }
        let (outcome, presentation) = result?;
        if let Some(presentation) = &presentation {
            self.announce_mcp_handoff(
                presentation,
                request.client_name.as_deref(),
                &outcome.session_id,
                !window.is_window_active(),
                cx,
            );
        }
        Ok(outcome)
    }

    fn resolve_handoff_target(
        &mut self,
        target: HandoffTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(usize, String), String> {
        match target {
            HandoffTarget::Existing { tab_id } => {
                let index = self
                    .tab_index_for(&tab_id)
                    .ok_or_else(|| format!("The target session \"{tab_id}\" is no longer open."))?;
                Ok((index, tab_id))
            }
            HandoffTarget::Open { launch } => {
                let index = self
                    .open_saved_profile_launch(*launch, window, cx)
                    .ok_or_else(|| "The saved connection could not open a new tab.".to_string())?;
                let session_id = self.handoff_session_id(index)?;
                Ok((index, session_id))
            }
        }
    }

    fn handoff_session_id(&self, index: usize) -> Result<String, String> {
        self.tabs
            .get(index)
            .and_then(|tab| tab.binding.as_ref())
            .map(|binding| binding.tab_id().to_string())
            .ok_or_else(|| "The session is no longer open.".to_string())
    }

    fn announce_mcp_handoff(
        &self,
        presentation: &HandoffPresentation,
        client_name: Option<&str>,
        session_id: &str,
        background: bool,
        cx: &mut Context<Self>,
    ) {
        let locale = self.ui.locale.read(cx);
        let fallback = text(locale, keys::mcp::INDICATOR_CLIENT_FALLBACK);
        let client = safe_display(client_name, &fallback);
        let action = match presentation {
            HandoffPresentation::OpenSession { host_name } => {
                let target = safe_display(Some(host_name), "host");
                translate(
                    locale,
                    keys::mcp::HANDOFF_ACTION_OPEN_SESSION,
                    &[("target", ArgumentValue::Text(&target))],
                )
            }
            HandoffPresentation::StageCommand { target } => {
                let target = safe_display(Some(target), "session");
                translate(
                    locale,
                    keys::mcp::HANDOFF_ACTION_STAGE_COMMAND,
                    &[("target", ArgumentValue::Text(&target))],
                )
            }
            HandoffPresentation::OpenSftpPath { host_name } => {
                let target = safe_display(Some(host_name), "host");
                translate(
                    locale,
                    keys::mcp::HANDOFF_ACTION_OPEN_SFTP_PATH,
                    &[("target", ArgumentValue::Text(&target))],
                )
            }
            HandoffPresentation::FocusSession => {
                text(locale, keys::mcp::HANDOFF_ACTION_FOCUS_SESSION)
            }
            HandoffPresentation::OpenMonitor { host_name } => {
                let target = safe_display(Some(host_name), "host");
                translate(
                    locale,
                    keys::mcp::HANDOFF_ACTION_OPEN_MONITOR,
                    &[("target", ArgumentValue::Text(&target))],
                )
            }
        };
        let message = translate(
            locale,
            keys::mcp::HANDOFF_MESSAGE,
            &[
                ("client", ArgumentValue::Text(&client)),
                ("action", ArgumentValue::Text(&action)),
            ],
        );
        let toast_title = text(locale, keys::mcp::HANDOFF_TOAST_TITLE);
        let notification_title = text(locale, keys::mcp::HANDOFF_NOTIFICATION_TITLE);
        let tab_id = Some(session_id.to_string());
        self.push_toast(
            ToastVariant::Default,
            toast_title,
            Some(message.clone()),
            cx,
        );
        if !background {
            return;
        }
        let services = self.factory.sessions.services();
        let runtime = services.shared.runtime.clone();
        runtime.spawn(async move {
            let request = NotificationRequest {
                title: notification_title,
                subtitle: None,
                body: message,
                tab_id,
                sound: false,
            };
            if let Err(error) =
                notification::show(services.shared.platform.notifications.as_ref(), request).await
            {
                eprintln!("tterm-gpui: failed to show an MCP handoff notification: {error}");
            }
        });
    }
}

fn restore_handoff_focus(previous: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    match previous {
        Some(handle) => handle.focus(window, cx),
        None => window.blur(cx),
    }
}

fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an MCP handoff label: {error}");
        key.as_str().to_string()
    })
}

fn translate(
    locale: &Locale,
    key: TranslationKey,
    arguments: &[(&'static str, ArgumentValue<'_>)],
) -> String {
    locale
        .translate(TranslationRequest::new(key).arguments(arguments))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an MCP handoff label: {error}");
            key.as_str().to_string()
        })
}
