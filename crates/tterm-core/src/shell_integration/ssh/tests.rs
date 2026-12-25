use crate::events::ssh::UnavailableReason;

use super::{
    ShellIntegrationChoice, announces_shell_integration_fallback, shell_integration_choice,
    shell_integration_payload, ssh_shell_integration_enabled,
};

#[test]
fn round_trips_through_the_stored_value() {
    for (value, choice, name) in [
        (None, ShellIntegrationChoice::Default, "default"),
        (Some(true), ShellIntegrationChoice::On, "on"),
        (Some(false), ShellIntegrationChoice::Off, "off"),
    ] {
        assert_eq!(shell_integration_choice(value), choice);
        assert_eq!(choice.as_str(), name);
        assert_eq!(shell_integration_payload(choice), value);
    }
}

#[test]
fn follows_the_setting_unless_the_connection_chose() {
    assert!(ssh_shell_integration_enabled(None, true));
    assert!(!ssh_shell_integration_enabled(None, false));
    assert!(!ssh_shell_integration_enabled(Some(false), true));
    assert!(ssh_shell_integration_enabled(Some(true), false));
}

#[test]
fn stays_quiet_about_the_hosts_own_answers_unless_the_connection_turned_it_on() {
    let reasons = [
        UnavailableReason::Shell {
            shell: "tcsh".to_string(),
        },
        UnavailableReason::NoReply,
        UnavailableReason::WriteFailed,
        UnavailableReason::Path,
    ];
    for reason in &reasons {
        assert!(
            !announces_shell_integration_fallback(None, reason),
            "{reason:?}"
        );
        assert!(
            announces_shell_integration_fallback(Some(true), reason),
            "{reason:?}"
        );
    }
}

#[test]
fn tells_about_failures_a_reconnect_may_not_meet_again() {
    for reason in [
        UnavailableReason::Rejected,
        UnavailableReason::TimedOut,
        UnavailableReason::Failed,
    ] {
        assert!(announces_shell_integration_fallback(None, &reason));
    }
}
