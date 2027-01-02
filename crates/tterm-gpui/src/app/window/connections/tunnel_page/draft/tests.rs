//! The editor's draft validation, for every kind of forward.

use tterm_core::i18n::keys;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

use super::{DEFAULT_HOST, TunnelDraftError, TunnelRuleDraft, parse_port};

fn saved_rule(id: &str, kind: TunnelKind) -> TunnelRule {
    TunnelRule {
        id: id.to_string(),
        name: "Production DB".to_string(),
        profile_id: "prod".to_string(),
        kind,
        bind_host: "127.0.0.1".to_string(),
        bind_port: 5432,
        dest_host: "db.internal".to_string(),
        dest_port: 5432,
        auto_start: true,
    }
}

fn local_draft() -> TunnelRuleDraft {
    let mut draft = TunnelRuleDraft::for_new(Some("prod".to_string()));
    draft.name = "  Production DB  ".to_string();
    draft.bind_port_text = "5432".to_string();
    draft.target_host = " db.internal ".to_string();
    draft.target_port_text = "5432".to_string();
    draft
}

#[test]
fn a_new_draft_starts_on_the_loopback_forward_the_dialog_describes() {
    let draft = TunnelRuleDraft::for_new(None);

    assert_eq!(draft.kind, TunnelKind::Local);
    assert_eq!(draft.bind_address, DEFAULT_HOST);
    assert_eq!(draft.target_host, DEFAULT_HOST);
    assert_eq!(draft.profile_id, "");
    assert!(draft.bind_port_text.is_empty());
    assert!(draft.target_port_text.is_empty());
    assert!(!draft.auto_start);
    assert!(!draft.is_editing());

    let with_host = TunnelRuleDraft::for_new(Some("prod".to_string()));
    assert_eq!(with_host.profile_id, "prod");
}

#[test]
fn a_local_draft_becomes_a_trimmed_local_rule() {
    let rule = local_draft().to_rule().expect("a complete local draft");

    assert_eq!(rule.kind, TunnelKind::Local);
    assert_eq!(rule.name, "Production DB");
    assert_eq!(rule.profile_id, "prod");
    assert_eq!(rule.bind_host, "127.0.0.1");
    assert_eq!(rule.bind_port, 5432);
    assert_eq!(rule.dest_host, "db.internal");
    assert_eq!(rule.dest_port, 5432);
    assert!(!rule.auto_start);
    assert!(rule.id.starts_with("tunnel-"), "the draft mints a rule id");
}

#[test]
fn a_remote_draft_keeps_its_own_listen_and_destination_addresses() {
    let mut draft = local_draft();
    draft.kind = TunnelKind::Remote;
    draft.bind_address = " 0.0.0.0 ".to_string();
    draft.bind_port_text = " 2222 ".to_string();
    draft.target_host = "127.0.0.1".to_string();
    draft.target_port_text = "22".to_string();

    let rule = draft.to_rule().expect("a complete remote draft");

    assert_eq!(rule.kind, TunnelKind::Remote);
    assert_eq!(rule.bind_host, "0.0.0.0");
    assert_eq!(rule.bind_port, 2222);
    assert_eq!(rule.dest_host, "127.0.0.1");
    assert_eq!(rule.dest_port, 22);
}

#[test]
fn a_dynamic_draft_drops_the_destination_it_no_longer_uses() {
    let mut draft = local_draft();
    draft.kind = TunnelKind::Dynamic;
    draft.bind_port_text = "1080".to_string();

    let rule = draft
        .to_rule()
        .expect("a dynamic draft needs no destination");

    assert_eq!(rule.kind, TunnelKind::Dynamic);
    assert_eq!(rule.bind_port, 1080);
    assert!(rule.dest_host.is_empty());
    assert_eq!(rule.dest_port, 0);
}

#[test]
fn an_edited_draft_keeps_the_rule_it_edits() {
    let saved = saved_rule("tunnel-1", TunnelKind::Local);
    let draft = TunnelRuleDraft::for_edit(&saved);

    assert!(draft.is_editing());
    assert_eq!(draft.editing_id.as_deref(), Some("tunnel-1"));
    assert_eq!(draft.name, "Production DB");
    assert_eq!(draft.bind_port_text, "5432");
    assert_eq!(draft.target_host, "db.internal");
    assert_eq!(draft.target_port_text, "5432");
    assert!(draft.auto_start);

    let rule = draft.to_rule().expect("the saved rule is still complete");
    assert_eq!(rule.id, "tunnel-1");
    assert!(rule.auto_start);
}

#[test]
fn an_edited_dynamic_rule_shows_no_destination() {
    let mut saved = saved_rule("tunnel-2", TunnelKind::Dynamic);
    saved.dest_host.clear();
    saved.dest_port = 0;
    let mut draft = TunnelRuleDraft::for_edit(&saved);

    assert!(draft.target_host.is_empty());
    assert!(draft.target_port_text.is_empty());

    // Text typed before switching to Dynamic must not resurface in the rule.
    draft.target_host = "leftover".to_string();
    draft.target_port_text = "1".to_string();
    let rule = draft
        .to_rule()
        .expect("a dynamic draft needs no destination");
    assert!(rule.dest_host.is_empty());
    assert_eq!(rule.dest_port, 0);
}

#[test]
fn a_new_draft_keeps_its_minted_id_until_it_is_saved() {
    let draft = local_draft();
    let first = draft.to_rule().expect("complete");
    let second = draft.to_rule().expect("complete");
    assert_eq!(first.id, second.id, "a retried save updates one rule");

    let other = local_draft().to_rule().expect("complete");
    assert_ne!(first.id, other.id, "two drafts are two rules");
}

#[test]
fn ports_are_whole_numbers_in_range() {
    assert_eq!(parse_port("5432"), Some(5432));
    assert_eq!(parse_port(" 22 "), Some(22));
    assert_eq!(parse_port("1"), Some(1));
    assert_eq!(parse_port("65535"), Some(65535));

    for invalid in ["", "   ", "0", "65536", "-1", "80.5", "8o80", "99999999999"] {
        assert_eq!(parse_port(invalid), None, "{invalid} is not a port");
    }
}

#[test]
fn a_missing_or_out_of_range_port_names_the_field_that_needs_it() {
    for bind_port_text in ["", "0", "65536", "eighty"] {
        let mut draft = local_draft();
        draft.bind_port_text = bind_port_text.to_string();
        assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::BindPort);
    }

    for target_port_text in ["", "0", "65536", "abc"] {
        let mut draft = local_draft();
        draft.target_port_text = target_port_text.to_string();
        assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::TargetPort);
    }
}

#[test]
fn every_required_field_names_itself_when_it_is_blank() {
    let mut draft = local_draft();
    draft.name = "   ".to_string();
    assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::Name);

    let mut draft = local_draft();
    draft.profile_id = " ".to_string();
    assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::Profile);

    let mut draft = local_draft();
    draft.bind_address = "".to_string();
    assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::BindAddress);

    let mut draft = local_draft();
    draft.target_host = "  ".to_string();
    assert_eq!(draft.to_rule().unwrap_err(), TunnelDraftError::TargetHost);
}

#[test]
fn a_dynamic_draft_is_saved_from_only_the_fields_it_shows() {
    let mut draft = TunnelRuleDraft::for_new(Some("prod".to_string()));
    draft.name = "SOCKS".to_string();
    draft.kind = TunnelKind::Dynamic;
    draft.bind_port_text = "1080".to_string();
    draft.target_host.clear();
    draft.target_port_text.clear();

    let rule = draft.to_rule().expect("nothing else is required");
    assert_eq!(rule.kind, TunnelKind::Dynamic);
    assert_eq!(rule.dest_port, 0);
}

#[test]
fn each_field_message_has_its_catalogue_key() {
    assert_eq!(
        TunnelDraftError::Name.message_key(),
        Some(keys::tunnels::ERROR_NAME_REQUIRED)
    );
    assert_eq!(
        TunnelDraftError::Profile.message_key(),
        Some(keys::tunnels::ERROR_HOST_REQUIRED)
    );
    assert_eq!(
        TunnelDraftError::BindAddress.message_key(),
        Some(keys::tunnels::ERROR_BIND_HOST_REQUIRED)
    );
    assert_eq!(
        TunnelDraftError::BindPort.message_key(),
        Some(keys::tunnels::ERROR_BIND_PORT_INVALID)
    );
    assert_eq!(
        TunnelDraftError::TargetHost.message_key(),
        Some(keys::tunnels::ERROR_DEST_HOST_REQUIRED)
    );
    assert_eq!(
        TunnelDraftError::TargetPort.message_key(),
        Some(keys::tunnels::ERROR_DEST_PORT_INVALID)
    );

    let core = TunnelDraftError::Core("The core refused the rule".to_string());
    assert_eq!(core.message_key(), None);
    assert_eq!(core.message(), Some("The core refused the rule"));
    assert_eq!(TunnelDraftError::Name.message(), None);
}

#[test]
fn listener_drafts_keep_the_local_binding_private_and_never_auto_start() {
    for (listener, target) in [
        ("0.0.0.0:3306", "127.0.0.1"),
        ("[::]:3306", "::1"),
        ("192.0.2.4:3306", "192.0.2.4"),
    ] {
        let draft = TunnelRuleDraft::for_listener(Some("prod".into()), listener.parse().unwrap());
        assert!(!draft.is_editing());
        let rule = draft.to_rule().unwrap();
        assert!(!rule.auto_start);
        assert_eq!(rule.kind, TunnelKind::Local);
        assert_eq!(rule.profile_id, "prod");
        assert_eq!(rule.bind_host, "127.0.0.1");
        assert_eq!(rule.dest_host, target);
        assert_eq!((rule.bind_port, rule.dest_port), (3306, 3306));
    }
    let unsaved = TunnelRuleDraft::for_listener(None, "127.0.0.1:8080".parse().unwrap());
    assert!(matches!(unsaved.to_rule(), Err(TunnelDraftError::Profile)));
}
