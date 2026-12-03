//! The credentials dialog's field keys and its round-by-round merging.

use std::collections::HashMap;

use tterm_core::tunnel::credentials::{
    CredentialKind, CredentialRequest, JumpCredentials, TunnelCredentials,
};
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

use super::{CredentialFlowState, credential_field_key, merge_credentials};

fn request(hop: Option<usize>, kind: CredentialKind) -> CredentialRequest {
    CredentialRequest {
        hop,
        kind,
        label: match hop {
            Some(index) => format!("ops@bastion-{index}:22"),
            None => "deploy@target:22".to_string(),
        },
        incorrect: false,
    }
}

fn values(entries: &[(&str, &str)]) -> HashMap<String, String> {
    entries
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect()
}

fn rule() -> TunnelRule {
    TunnelRule {
        id: "tunnel-1".to_string(),
        name: "Database".to_string(),
        profile_id: "prod".to_string(),
        kind: TunnelKind::Local,
        bind_host: "127.0.0.1".to_string(),
        bind_port: 5432,
        dest_host: "db.internal".to_string(),
        dest_port: 5432,
        auto_start: false,
    }
}

#[test]
fn a_field_key_names_its_host_and_the_kind_of_secret() {
    assert_eq!(
        credential_field_key(&request(None, CredentialKind::Password)),
        "target:password"
    );
    assert_eq!(
        credential_field_key(&request(None, CredentialKind::Passphrase)),
        "target:passphrase"
    );
    assert_eq!(
        credential_field_key(&request(Some(0), CredentialKind::Password)),
        "0:password"
    );
    assert_eq!(
        credential_field_key(&request(Some(2), CredentialKind::Passphrase)),
        "2:passphrase"
    );
}

#[test]
fn one_round_answers_the_target_and_remembers_the_choice() {
    let entered = merge_credentials(
        &TunnelCredentials::default(),
        &[request(None, CredentialKind::Password)],
        &values(&[("target:password", "secret")]),
        true,
    );

    assert_eq!(entered.password.as_deref(), Some("secret"));
    assert_eq!(entered.key_passphrase, None);
    assert!(entered.remember);
    assert!(entered.jump_hosts.is_empty());
}

#[test]
fn a_passphrase_lands_in_its_own_field() {
    let entered = merge_credentials(
        &TunnelCredentials::default(),
        &[request(None, CredentialKind::Passphrase)],
        &values(&[("target:passphrase", "unlock")]),
        false,
    );

    assert_eq!(entered.key_passphrase.as_deref(), Some("unlock"));
    assert_eq!(entered.password, None);
    assert!(!entered.remember);
}

#[test]
fn jump_host_answers_are_kept_per_hop() {
    let requests = [
        request(Some(0), CredentialKind::Password),
        request(Some(1), CredentialKind::Passphrase),
    ];
    let entered = merge_credentials(
        &TunnelCredentials::default(),
        &requests,
        &values(&[("0:password", "hop-pw"), ("1:passphrase", "hop-pp")]),
        false,
    );

    assert_eq!(entered.jump_hosts.len(), 2);
    assert_eq!(entered.jump_hosts[0].index, 0);
    assert_eq!(entered.jump_hosts[0].password.as_deref(), Some("hop-pw"));
    assert_eq!(entered.jump_hosts[0].key_passphrase, None);
    assert_eq!(entered.jump_hosts[1].index, 1);
    assert_eq!(entered.jump_hosts[1].password, None);
    assert_eq!(
        entered.jump_hosts[1].key_passphrase.as_deref(),
        Some("hop-pp")
    );
}

#[test]
fn a_later_round_keeps_the_earlier_answers() {
    let first = merge_credentials(
        &TunnelCredentials::default(),
        &[
            request(None, CredentialKind::Password),
            request(Some(0), CredentialKind::Password),
        ],
        &values(&[("target:password", "secret"), ("0:password", "hop-pw")]),
        true,
    );

    // The backend re-asks only for the passphrase that did not unlock a key.
    let mut incorrect = request(Some(1), CredentialKind::Passphrase);
    incorrect.incorrect = true;
    let second = merge_credentials(
        &first,
        &[incorrect],
        &values(&[("1:passphrase", "right")]),
        false,
    );

    assert_eq!(second.password.as_deref(), Some("secret"));
    assert!(second.remember, "a remembered answer stays remembered");
    assert_eq!(second.jump_hosts.len(), 2);
    assert_eq!(second.jump_hosts[0].password.as_deref(), Some("hop-pw"));
    assert_eq!(
        second.jump_hosts[1].key_passphrase.as_deref(),
        Some("right")
    );
}

#[test]
fn a_field_the_round_does_not_mention_keeps_its_answer() {
    let previous = TunnelCredentials {
        password: Some("secret".to_string()),
        jump_hosts: vec![JumpCredentials {
            index: 0,
            password: Some("hop-pw".to_string()),
            key_passphrase: None,
        }],
        ..TunnelCredentials::default()
    };

    let entered = merge_credentials(
        &previous,
        &[request(Some(0), CredentialKind::Password)],
        &values(&[("0:password", "corrected")]),
        false,
    );

    assert_eq!(entered.password.as_deref(), Some("secret"));
    assert_eq!(entered.jump_hosts[0].password.as_deref(), Some("corrected"));
}

#[test]
fn a_flow_needs_every_field_before_it_can_connect() {
    let mut flow = CredentialFlowState::new(
        rule(),
        vec![
            request(None, CredentialKind::Password),
            request(Some(0), CredentialKind::Passphrase),
        ],
    );

    assert!(!flow.is_complete(&HashMap::new()));
    assert!(!flow.is_complete(&values(&[("target:password", "secret")])));
    assert!(!flow.is_complete(&values(&[
        ("target:password", "secret"),
        ("0:passphrase", ""),
    ])));
    assert!(flow.is_complete(&values(&[
        ("target:password", "secret"),
        ("0:passphrase", "unlock"),
    ])));

    flow.busy = true;
    assert!(flow.is_complete(&values(&[
        ("target:password", "secret"),
        ("0:passphrase", "unlock"),
    ])));
}

#[test]
fn saving_a_password_is_offered_only_when_one_is_asked_for() {
    let password_flow =
        CredentialFlowState::new(rule(), vec![request(None, CredentialKind::Password)]);
    assert!(password_flow.has_password());

    let passphrase_flow =
        CredentialFlowState::new(rule(), vec![request(Some(0), CredentialKind::Passphrase)]);
    assert!(!passphrase_flow.has_password());
}

#[test]
fn submitting_carries_the_previous_rounds_forward() {
    let mut flow =
        CredentialFlowState::new(rule(), vec![request(Some(0), CredentialKind::Password)]);
    flow.entered = merge_credentials(
        &TunnelCredentials::default(),
        &[request(None, CredentialKind::Password)],
        &values(&[("target:password", "secret")]),
        false,
    );

    let submitted = flow.submitted(&values(&[("0:password", "hop-pw")]), true);

    assert_eq!(submitted.password.as_deref(), Some("secret"));
    assert_eq!(submitted.jump_hosts[0].password.as_deref(), Some("hop-pw"));
    assert!(submitted.remember);
}
