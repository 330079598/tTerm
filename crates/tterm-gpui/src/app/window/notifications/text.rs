//! The words a notification shows, translated in the window's language.
//!
//! The body arrives structured so the controller stays free of a window; this
//! module turns it into the same title, subtitle and text the React client
//! builds in `describeEvent`.

use std::collections::BTreeMap;

use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::status::{AgentAnnouncementState, agent_display_name_with_custom};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::notification::terminal::format_command_duration;

use crate::locale::Locale;

use super::NotificationBody;

/// The longest command a notification names, as the React hook truncates it.
const MAX_COMMAND_LENGTH: usize = 80;
/// The title a notification falls back to when its tab has no label.
pub(super) const DEFAULT_TITLE: &str = "tTerm";

/// The title, subtitle and text one notification shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NotificationText {
    pub title: String,
    pub subtitle: Option<String>,
    pub body: String,
}

impl NotificationText {
    /// The one-line title a toast shows: a program's own title leads, with
    /// the tab it came from after a separator.
    pub(super) fn toast_title(&self) -> String {
        match &self.subtitle {
            Some(subtitle) => format!("{} · {subtitle}", self.title),
            None => self.title.clone(),
        }
    }
}

/// Turns one structured body into the text the user reads.
pub(crate) fn describe(
    locale: &Locale,
    tab_title: &str,
    body: &NotificationBody,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> NotificationText {
    let tab_title = if tab_title.trim().is_empty() {
        DEFAULT_TITLE.to_string()
    } else {
        tab_title.to_string()
    };
    match body {
        // A program's own title leads; the tab says where it came from.
        NotificationBody::Request {
            title: Some(title),
            body,
        } => NotificationText {
            title: title.clone(),
            subtitle: Some(tab_title),
            body: body.clone(),
        },
        NotificationBody::Request { title: None, body } => NotificationText {
            title: tab_title,
            subtitle: None,
            body: body.clone(),
        },
        NotificationBody::Bell => NotificationText {
            title: tab_title,
            subtitle: None,
            body: translated(locale, TranslationRequest::new(keys::notifications::BELL)),
        },
        NotificationBody::Agent { agent, state } => {
            let name = agent_display_name_with_custom(agent, custom_agents);
            let arguments = [("agent", ArgumentValue::Text(name.as_str()))];
            NotificationText {
                title: tab_title,
                subtitle: None,
                body: translated(
                    locale,
                    TranslationRequest::new(agent_key(*state)).arguments(&arguments),
                ),
            }
        }
        NotificationBody::Command {
            command,
            exit_code,
            duration_ms,
        } => NotificationText {
            title: tab_title,
            subtitle: None,
            body: describe_command(locale, command.as_deref(), *exit_code, *duration_ms),
        },
    }
}

/// The line a finished command shows, with the status the shell reported.
fn describe_command(
    locale: &Locale,
    command: Option<&str>,
    exit_code: Option<i64>,
    duration_ms: f64,
) -> String {
    let fallback = translated(
        locale,
        TranslationRequest::new(keys::notifications::A_COMMAND),
    );
    let command = match command.filter(|command| !command.is_empty()) {
        Some(command) if command.len() > MAX_COMMAND_LENGTH => {
            let mut truncated: String = command
                .chars()
                .take(MAX_COMMAND_LENGTH.saturating_sub(1))
                .collect();
            truncated.push('…');
            truncated
        }
        Some(command) => command.to_string(),
        None => fallback,
    };
    let duration = format_command_duration(duration_ms);
    let arguments = [
        ("command", ArgumentValue::Text(&command)),
        ("duration", ArgumentValue::Text(&duration)),
    ];
    match exit_code {
        Some(code) if code != 0 => {
            let mut arguments = arguments.to_vec();
            arguments.push(("code", ArgumentValue::Number(code as f64)));
            translated(
                locale,
                TranslationRequest::new(keys::notifications::COMMAND_FAILED).arguments(&arguments),
            )
        }
        Some(_) => translated(
            locale,
            TranslationRequest::new(keys::notifications::COMMAND_SUCCEEDED).arguments(&arguments),
        ),
        None => translated(
            locale,
            TranslationRequest::new(keys::notifications::COMMAND_FINISHED).arguments(&arguments),
        ),
    }
}

fn agent_key(state: AgentAnnouncementState) -> TranslationKey {
    match state {
        AgentAnnouncementState::Waiting => keys::notifications::AGENT_WAITING,
        AgentAnnouncementState::Done => keys::notifications::AGENT_DONE,
        AgentAnnouncementState::Error => keys::notifications::AGENT_ERROR,
    }
}

/// Translates one request, falling back to the key so a missing catalogue
/// entry is visible instead of blank.
fn translated(locale: &Locale, request: TranslationRequest<'_>) -> String {
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a notification: {error}");
        request.key.as_str().to_string()
    })
}
