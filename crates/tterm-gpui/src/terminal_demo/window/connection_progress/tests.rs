//! The connection labels the strip and the terminal banners show.

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::ssh::{SshConnectionProgressPayload, UnavailableReason};
use tterm_core::i18n::language::Language;

use super::{connection_display, progress_label, shell_integration_reason};
use crate::locale::Locale;

fn locale() -> Locale {
    Locale::new(Language::En)
}

fn retrying() -> SshConnectionProgressPayload {
    SshConnectionProgressPayload::new("retrying", "Reconnecting")
        .reason("connection reset")
        .retry_attempt(2, 4.6)
        .retry_max(5)
}

#[test]
fn a_retry_phase_renders_its_reason_delay_and_attempt() {
    assert_eq!(
        progress_label(&locale(), &retrying()),
        "Disconnected (connection reset). Reconnecting in 5s (attempt 2/5)"
    );
}

#[test]
fn a_retry_phase_without_structured_fields_still_prints_a_usable_status() {
    let progress = SshConnectionProgressPayload::new("retrying", "Reconnecting");
    assert_eq!(
        progress_label(&locale(), &progress),
        "Disconnected (). Reconnecting in 1s (attempt 1/0)"
    );
}

#[test]
fn an_exhausted_retry_names_the_attempt_limit_and_the_reason() {
    let progress =
        SshConnectionProgressPayload::new("retry_exhausted", "Reconnect attempts exhausted")
            .reason("timed out")
            .retry_max(5);
    assert_eq!(
        progress_label(&locale(), &progress),
        "Automatic reconnect failed after 5 attempts: timed out"
    );
}

#[test]
fn a_waiting_serial_port_names_its_port_and_reason() {
    let progress = SshConnectionProgressPayload::new("serial_waiting", "waiting")
        .host("/dev/tty.usbserial", 0)
        .reason("unplugged");
    assert_eq!(
        progress_label(&locale(), &progress),
        "/dev/tty.usbserial disconnected (unplugged). Waiting for it to come back"
    );
}

#[test]
fn a_jump_connecting_phase_names_the_numbered_hop_and_its_address() {
    let progress = SshConnectionProgressPayload::new("jump_connecting", "")
        .hop(1, 2)
        .host("proxy.internal", 22);
    assert_eq!(
        progress_label(&locale(), &progress),
        "Connecting to jump host #1/2 proxy.internal:22"
    );
}

#[test]
fn a_jump_connecting_phase_without_a_hop_number_falls_back_to_the_generic_name() {
    let progress =
        SshConnectionProgressPayload::new("jump_connecting", "").host("proxy.internal", 2222);
    assert_eq!(
        progress_label(&locale(), &progress),
        "Connecting to jump host proxy.internal:2222"
    );
}

#[test]
fn every_hop_phase_renders_its_own_wording() {
    let checking = SshConnectionProgressPayload::new("jump_host_key_checking", "")
        .hop(2, 3)
        .host("jump-b", 22);
    assert_eq!(
        progress_label(&locale(), &checking),
        "Checking jump host #2/3 fingerprint for jump-b:22"
    );
    let authenticating = SshConnectionProgressPayload::new("jump_authenticating", "")
        .hop(1, 3)
        .username("deploy");
    assert_eq!(
        progress_label(&locale(), &authenticating),
        "Authenticating jump host #1/3 as deploy"
    );
    let connected = SshConnectionProgressPayload::new("jump_connected", "").hop(1, 1);
    assert_eq!(
        progress_label(&locale(), &connected),
        "jump host #1/1 connected"
    );
}

#[test]
fn every_target_phase_renders_its_own_wording() {
    let tunnel = SshConnectionProgressPayload::new("tunnel_opening", "").host("target", 2222);
    assert_eq!(
        progress_label(&locale(), &tunnel),
        "Opening tunnel to target:2222"
    );
    let connecting = SshConnectionProgressPayload::new("target_connecting", "").host("target", 22);
    assert_eq!(
        progress_label(&locale(), &connecting),
        "Connecting to target target:22"
    );
    let checking =
        SshConnectionProgressPayload::new("target_host_key_checking", "").host("target", 22);
    assert_eq!(
        progress_label(&locale(), &checking),
        "Checking target fingerprint for target:22"
    );
    let authenticating =
        SshConnectionProgressPayload::new("target_authenticating", "").username("root");
    assert_eq!(
        progress_label(&locale(), &authenticating),
        "Authenticating target as root"
    );
}

#[test]
fn the_remaining_phases_fall_back_to_the_catalogue_wording() {
    assert_eq!(
        progress_label(
            &locale(),
            &SshConnectionProgressPayload::new("resolving_credentials", "")
        ),
        "Resolving saved credentials"
    );
    assert_eq!(
        progress_label(&locale(), &SshConnectionProgressPayload::new("ready", "")),
        "Connection ready"
    );
    assert_eq!(
        progress_label(
            &locale(),
            &SshConnectionProgressPayload::new("some_unknown_phase", "")
        ),
        "some unknown phase"
    );
}

#[test]
fn a_message_from_the_backend_wins_over_the_catalogue_wording() {
    let progress = SshConnectionProgressPayload::new("target_connecting", "Connecting to target…");
    assert_eq!(
        progress_label(&locale(), &progress),
        "Connecting to target…"
    );
}

#[test]
fn a_connection_is_displayed_with_its_user_host_and_port() {
    let connection = PtyConnectionOptions {
        host: Some("example.test".to_string()),
        port: Some(2222),
        username: Some("deploy".to_string()),
        ..PtyConnectionOptions::default()
    };
    assert_eq!(
        connection_display(&locale(), &connection),
        "deploy@example.test:2222"
    );
}

#[test]
fn a_connection_without_a_port_or_user_keeps_the_defaults() {
    let connection = PtyConnectionOptions {
        host: Some("example.test".to_string()),
        ..PtyConnectionOptions::default()
    };
    assert_eq!(
        connection_display(&locale(), &connection),
        "example.test:22"
    );
    let unknown = PtyConnectionOptions::default();
    assert_eq!(connection_display(&locale(), &unknown), "unknown-host:22");
}

#[test]
fn every_shell_integration_reason_is_localized() {
    let locale = locale();
    assert_eq!(
        shell_integration_reason(
            &locale,
            &UnavailableReason::Shell {
                shell: "/bin/tcsh".to_string()
            }
        ),
        "The login shell is /bin/tcsh; only bash, zsh and fish are supported"
    );
    assert_eq!(
        shell_integration_reason(&locale, &UnavailableReason::NoReply),
        "The server did not run the installer (no POSIX sh, or a network device, Windows server or forced command)"
    );
    assert_eq!(
        shell_integration_reason(&locale, &UnavailableReason::TimedOut),
        "Installing or starting timed out"
    );
    assert_eq!(
        shell_integration_reason(&locale, &UnavailableReason::Failed),
        "The SSH channel failed"
    );
}

#[test]
fn a_serial_connection_is_shown_by_its_port_path() {
    let connection = PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        serial: Some(tterm_core::serial::SerialOptions {
            port: " /dev/tty.usbserial-1410 ".to_string(),
            ..tterm_core::serial::settings::default_serial_options()
        }),
        ..PtyConnectionOptions::default()
    };
    assert_eq!(
        connection_display(&locale(), &connection),
        "/dev/tty.usbserial-1410"
    );
}

#[test]
fn a_serial_connection_without_a_port_falls_back_to_the_unknown_host_label() {
    let connection = PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        serial: Some(tterm_core::serial::SerialOptions {
            port: "   ".to_string(),
            ..tterm_core::serial::settings::default_serial_options()
        }),
        ..PtyConnectionOptions::default()
    };
    assert_eq!(connection_display(&locale(), &connection), "unknown-host");
}
