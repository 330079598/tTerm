use tterm_core::config::AppConfig;
use tterm_core::events::ssh::SshConnectionProgressPayload;

use super::events::{attempt_ended, connection_state};
use super::title::{TitleUpdate, classify_title_update};
use super::{DEFAULT_TITLE, startup_config};
use crate::terminal_demo::binding::scoped::ConnectionState;

#[test]
fn connection_progress_maps_to_the_scoped_connection_state() {
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new("ready", "ready")),
        ConnectionState::Connected
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new("retrying", "retrying")),
        ConnectionState::Reconnecting
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new(
            "retry_exhausted",
            "exhausted"
        )),
        ConnectionState::Error
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new(
            "host_key_checking",
            "checking"
        )),
        ConnectionState::Connecting
    );
}

/// A claim survives ordinary progress and is dropped only by the two phases
/// the core emits when an attempt fails or hands over to an automatic retry.
/// `failed` exists only in the state mapping above, so no producer can use it
/// to end a claim.
#[test]
fn only_a_failure_or_an_automatic_retry_ends_a_quick_connect_claim() {
    for phase in ["retrying", "retry_exhausted"] {
        assert!(attempt_ended(phase), "{phase} ends the explicit attempt");
    }
    for phase in [
        "connecting",
        "proxy_connecting",
        "jump_connecting",
        "jump_authenticating",
        "jump_connected",
        "tunnel_opening",
        "target_host_key_checking",
        "target_connecting",
        "target_authenticating",
        "target_authenticated",
        "ready",
    ] {
        assert!(!attempt_ended(phase), "{phase} must keep the claim");
    }
    assert!(
        !attempt_ended("failed"),
        "`failed` is not emitted by the core, so it cannot guard the claim"
    );
}

#[test]
fn default_title_marker_resolves_through_the_locale() {
    assert_eq!(
        classify_title_update(Some(DEFAULT_TITLE.to_string())),
        Some(TitleUpdate::Default)
    );
    assert_eq!(classify_title_update(None), None);
}

#[test]
fn a_program_title_is_preserved_verbatim() {
    assert_eq!(
        classify_title_update(Some("cargo test".to_string())),
        Some(TitleUpdate::Program("cargo test".to_string()))
    );
}

#[test]
fn startup_config_normalizes_before_views_read_it() {
    let loaded = AppConfig {
        ui_style: "floating".to_string(),
        ui_scale_percent: 85,
        close_behavior: "close".to_string(),
        ..AppConfig::default()
    };

    let config = startup_config(Ok(loaded));

    assert_eq!(config.ui_style, "classic");
    assert_eq!(config.ui_scale_percent, 90);
    assert_eq!(config.close_behavior, "ask");
}

#[test]
fn startup_config_uses_normalized_defaults_when_reading_fails() {
    let config = startup_config(Err("damaged config".to_string()));

    assert_eq!(config.ui_style, "islands");
    assert_eq!(config.secret_storage_mode, "system");
}

#[test]
fn saved_and_new_tabs_resolve_their_connection_theme() {
    use tterm_core::workspace::tab::{Tab, TabConnection, TabType};

    use crate::app_window::theme::{ResolvedTheme, resolve};

    let theme = resolve(&AppConfig::default(), true);
    let mut connection = TabConnection::default();
    connection.set_terminal_theme(Some("ocean".to_string()));
    let mut saved = Tab::new("saved", "Saved", TabType::Terminal);
    saved.set_connection(Some(connection));

    assert_eq!(
        theme.palette_for_tab(&saved),
        theme.terminal_palette_for(Some("ocean"))
    );
    assert_eq!(
        theme.palette_for_tab(&Tab::new("new", "New", TabType::Terminal)),
        theme.terminal_palette()
    );

    let mut missing = TabConnection::default();
    missing.set_terminal_theme(Some("missing".to_string()));
    let mut saved = Tab::new("missing", "Missing", TabType::Terminal);
    saved.set_connection(Some(missing));
    assert_eq!(theme.palette_for_tab(&saved), theme.terminal_palette());
    assert_eq!(ResolvedTheme::default(), theme);
}
