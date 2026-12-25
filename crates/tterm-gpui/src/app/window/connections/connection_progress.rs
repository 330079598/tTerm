//! The connection labels the SSH strip and the terminal banners draw, ported
//! from `getSshConnectionProgressLabel` and `getConnectionDisplay`.
//!
//! The core sends a connection phase with structured fields and an English
//! `message`. Only the retry phases and `serial_waiting` are rendered from
//! those fields, so they can be localized; every other phase shows the
//! backend's own message and falls back to the catalogue's wording when it has
//! none, exactly as the WebView does.

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::ssh::{SshConnectionProgressPayload, UnavailableReason};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};

use crate::locale::Locale;

/// The label the secondary line of the strip shows while a connection opens.
///
/// The retry phases render from their structured fields so the status is
/// localized; a phase the backend described keeps its message.
pub(in crate::app::window) fn progress_label(
    locale: &Locale,
    progress: &SshConnectionProgressPayload,
) -> String {
    match progress.phase.as_str() {
        "retrying" => {
            let reason = progress.reason.as_deref().unwrap_or_default();
            // The WebView never prints "in 0s": a delay the supervisor cannot
            // report reads as one second.
            let delay = progress.retry_delay_secs.unwrap_or(0.0).round().max(1.0);
            let attempt = f64::from(progress.retry_attempt.unwrap_or(1));
            let max = f64::from(progress.retry_max_attempts.unwrap_or(0));
            text_with(
                locale,
                keys::connection::SESSION_RECONNECT_RETRY_STATUS,
                &[
                    ("reason", ArgumentValue::Text(reason)),
                    ("delay", ArgumentValue::Number(delay)),
                    ("attempt", ArgumentValue::Number(attempt)),
                    ("max", ArgumentValue::Number(max)),
                ],
            )
        }
        "serial_waiting" => text_with(
            locale,
            keys::connection::SERIAL_CONTROLS_WAITING,
            &[
                (
                    "port",
                    ArgumentValue::Text(progress.host.as_deref().unwrap_or_default()),
                ),
                (
                    "reason",
                    ArgumentValue::Text(progress.reason.as_deref().unwrap_or_default()),
                ),
            ],
        ),
        "retry_exhausted" => {
            let reason = progress.reason.as_deref().unwrap_or_default();
            let count = f64::from(progress.retry_max_attempts.unwrap_or(0));
            text_with(
                locale,
                keys::connection::SESSION_RECONNECT_EXHAUSTED,
                &[
                    ("count", ArgumentValue::Number(count)),
                    ("reason", ArgumentValue::Text(reason)),
                ],
            )
        }
        _ => {
            if !progress.message.is_empty() {
                return progress.message.clone();
            }
            phase_label(locale, progress)
        }
    }
}

/// The catalogue wording for a phase the backend sent without a message.
fn phase_label(locale: &Locale, progress: &SshConnectionProgressPayload) -> String {
    let address = progress.host.as_deref().map(|host| {
        progress
            .port
            .filter(|port| *port != 0)
            .map_or_else(|| host.to_string(), |port| format!("{host}:{port}"))
    });
    let hop_suffix = address
        .as_deref()
        .map(|address| format!(" {address}"))
        .unwrap_or_default();
    let for_address = address
        .as_deref()
        .map(|address| format!(" for {address}"))
        .unwrap_or_default();
    let as_username = progress
        .username
        .as_deref()
        .map(|username| format!(" as {username}"))
        .unwrap_or_default();
    let to_address = address
        .as_deref()
        .map(|address| format!(" to {address}"))
        .unwrap_or_default();
    let hop = hop_label(locale, progress);
    match progress.phase.as_str() {
        "resolving_credentials" => text(locale, keys::connection::SESSION_RESOLVING_CREDENTIALS),
        "jump_connecting" => text_with(
            locale,
            keys::connection::SESSION_JUMP_CONNECTING,
            &[
                ("hop", ArgumentValue::Text(&hop)),
                ("address", ArgumentValue::Text(&hop_suffix)),
            ],
        ),
        "jump_host_key_checking" => text_with(
            locale,
            keys::connection::SESSION_JUMP_HOST_KEY_CHECKING,
            &[
                ("hop", ArgumentValue::Text(&hop)),
                ("forAddress", ArgumentValue::Text(&for_address)),
            ],
        ),
        "jump_authenticating" => text_with(
            locale,
            keys::connection::SESSION_JUMP_AUTHENTICATING,
            &[
                ("hop", ArgumentValue::Text(&hop)),
                ("asUsername", ArgumentValue::Text(&as_username)),
            ],
        ),
        "jump_connected" => text_with(
            locale,
            keys::connection::SESSION_JUMP_CONNECTED,
            &[("hop", ArgumentValue::Text(&hop))],
        ),
        "tunnel_opening" => text_with(
            locale,
            keys::connection::SESSION_TUNNEL_OPENING,
            &[("toAddress", ArgumentValue::Text(&to_address))],
        ),
        "target_connecting" => text_with(
            locale,
            keys::connection::SESSION_TARGET_CONNECTING,
            &[("address", ArgumentValue::Text(&hop_suffix))],
        ),
        "target_host_key_checking" => text_with(
            locale,
            keys::connection::SESSION_TARGET_HOST_KEY_CHECKING,
            &[("forAddress", ArgumentValue::Text(&for_address))],
        ),
        "target_authenticating" => text_with(
            locale,
            keys::connection::SESSION_TARGET_AUTHENTICATING,
            &[("asUsername", ArgumentValue::Text(&as_username))],
        ),
        "ready" => text(locale, keys::connection::SESSION_CONNECTION_READY),
        // An unknown phase still reads as words instead of an underscored id.
        _ => progress.phase.replace('_', " "),
    }
}

/// The jump host the phase belongs to, numbered when the backend says which.
fn hop_label(locale: &Locale, progress: &SshConnectionProgressPayload) -> String {
    let Some(index) = progress.hop_index.filter(|index| *index > 0) else {
        return text(locale, keys::connection::SESSION_JUMP_HOST_FALLBACK);
    };
    let total_suffix = progress
        .total_hops
        .filter(|total| *total > 0)
        .map(|total| format!("/{total}"))
        .unwrap_or_default();
    text_with(
        locale,
        keys::connection::SESSION_JUMP_HOST_INDEXED,
        &[
            ("index", ArgumentValue::Number(index as f64)),
            ("totalSuffix", ArgumentValue::Text(&total_suffix)),
        ],
    )
}

/// The address a connection is shown with: `user@host:port`, the port
/// defaulting to 22 as `getConnectionDisplay` does. A serial connection shows
/// its port path instead, and an unnamed port falls back to the unknown-host
/// label.
pub(in crate::app::window) fn connection_display(
    locale: &Locale,
    connection: &PtyConnectionOptions,
) -> String {
    if connection.connection_type.as_deref() == Some("serial") {
        return connection
            .serial
            .as_ref()
            .map(|serial| serial.port.trim())
            .filter(|port| !port.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| text(locale, keys::connection::SESSION_UNKNOWN_HOST));
    }
    let host = connection
        .host
        .as_deref()
        .filter(|host| !host.is_empty())
        .map_or_else(
            || text(locale, keys::connection::SESSION_UNKNOWN_HOST),
            str::to_owned,
        );
    let address = format!("{host}:{}", connection.port.unwrap_or(22));
    match connection
        .username
        .as_deref()
        .filter(|username| !username.is_empty())
    {
        Some(username) => format!("{username}@{address}"),
        None => address,
    }
}

/// Why shell integration did not start, in the user's language.
pub(in crate::app::window) fn shell_integration_reason(
    locale: &Locale,
    reason: &UnavailableReason,
) -> String {
    match reason {
        UnavailableReason::Shell { shell } => text_with(
            locale,
            keys::connection::SHELL_INTEGRATION_REASON_SHELL,
            &[("shell", ArgumentValue::Text(shell))],
        ),
        UnavailableReason::NoReply => {
            text(locale, keys::connection::SHELL_INTEGRATION_REASON_NO_REPLY)
        }
        UnavailableReason::WriteFailed => text(
            locale,
            keys::connection::SHELL_INTEGRATION_REASON_WRITE_FAILED,
        ),
        UnavailableReason::Path => text(locale, keys::connection::SHELL_INTEGRATION_REASON_PATH),
        UnavailableReason::Rejected => {
            text(locale, keys::connection::SHELL_INTEGRATION_REASON_REJECTED)
        }
        UnavailableReason::TimedOut => {
            text(locale, keys::connection::SHELL_INTEGRATION_REASON_TIMED_OUT)
        }
        UnavailableReason::Failed => {
            text(locale, keys::connection::SHELL_INTEGRATION_REASON_FAILED)
        }
    }
}

/// Translates one label, falling back to its catalogue key.
fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a connection label: {error}");
        key.as_str().to_string()
    })
}

/// Translates one label with its interpolation arguments.
fn text_with(
    locale: &Locale,
    key: TranslationKey,
    arguments: &[(&str, ArgumentValue<'_>)],
) -> String {
    locale
        .translate(TranslationRequest::new(key).arguments(arguments))
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a connection label: {error}");
            key.as_str().to_string()
        })
}

#[cfg(test)]
mod tests;
