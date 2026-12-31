use super::grants::{
    inherited_group_mcp_level_in, prune_grants_for_groups_in, prune_grants_for_hosts_in,
    resolve_group_grant, resolve_host_grant,
};
use super::host_view::{
    HostMetadata, HostViewOptions, allowed_tools, filter_hosts, group_path_matches, host_summary,
    normalize_group_path,
};
use super::policy::{PRODUCTION_CAP, REMOTE_CAP, decide, effective_level};
use super::redact::{StreamRedactor, redact_text};
use super::{
    CapabilityToggles, ClientNarrowing, HostGrant, McpAccessLevel, PolicyDecision, PolicyInput,
    SFTP_WRITE_TOOL_NAMES, TOOL_HOST_METRICS, TOOL_RUN_COMMAND, TOOL_RUN_COMMAND_MANY,
    TOOL_SEARCH_SESSION_LOGS, TOOL_SEND_TO_SESSION, TOOL_SFTP_DOWNLOAD, TOOL_SFTP_READ,
    TOOL_SFTP_UPLOAD, TOOL_START_TUNNEL, TUNNEL_WRITE_TOOL_NAMES, TemporaryGrant, ToolClass,
    UI_HANDOFF_TOOL_NAMES,
};
use crate::config::mcp_file::{
    McpGrants, McpSettings, load_mcp_grants_in, mcp_grants_path, save_mcp_grants_in,
    save_mcp_settings_in,
};
use crate::profiles::launch::SavedSshProfileSummary;
use crate::profiles::types::ProfileGroup;
use std::collections::BTreeMap;

const LEVELS: [McpAccessLevel; 5] = [
    McpAccessLevel::Hidden,
    McpAccessLevel::ReadOnly,
    McpAccessLevel::Confirm,
    McpAccessLevel::Trusted,
    McpAccessLevel::FullyTrusted,
];

const CLASSES: [ToolClass; 7] = [
    ToolClass::Inventory,
    ToolClass::Read,
    ToolClass::Exec,
    ToolClass::Write,
    ToolClass::SessionRead,
    ToolClass::SessionWrite,
    ToolClass::UiHandoff,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Allow,
    Deny,
    Confirm,
}

fn table(level: McpAccessLevel, class: ToolClass) -> Outcome {
    use McpAccessLevel::{Confirm, FullyTrusted, Hidden, ReadOnly, Trusted};
    use ToolClass::{Exec, Inventory, Read, SessionRead, SessionWrite, UiHandoff, Write};
    match (level, class) {
        (Hidden, _) => Outcome::Deny,
        (_, Inventory | Read | UiHandoff) => Outcome::Allow,
        (ReadOnly, Exec | Write | SessionWrite) => Outcome::Deny,
        (ReadOnly, SessionRead) => Outcome::Confirm,
        (Confirm, Exec | Write | SessionRead | SessionWrite) => Outcome::Confirm,
        (Trusted, Exec) => Outcome::Allow,
        (Trusted, Write | SessionRead | SessionWrite) => Outcome::Confirm,
        (FullyTrusted, Exec | Write) => Outcome::Allow,
        (FullyTrusted, SessionRead | SessionWrite) => Outcome::Confirm,
    }
}

fn outcome(decision: &PolicyDecision) -> Outcome {
    match decision {
        PolicyDecision::Allow => Outcome::Allow,
        PolicyDecision::Deny(_) => Outcome::Deny,
        PolicyDecision::Confirm(_) => Outcome::Confirm,
    }
}

fn input(level: McpAccessLevel, class: ToolClass) -> PolicyInput {
    PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_grant: HostGrant::new(level),
        tool_class: class,
        ..PolicyInput::default()
    }
}

#[test]
fn grant_table_covers_every_level_and_tool_class() {
    for level in LEVELS {
        for class in CLASSES {
            let decision = decide(&input(level, class));
            assert_eq!(
                outcome(&decision),
                table(level, class),
                "level {level:?} class {class:?}"
            );
        }
    }
}

#[test]
fn global_ceiling_caps_every_host_grant() {
    for ceiling in LEVELS {
        for class in CLASSES {
            let policy_input = PolicyInput {
                enabled: true,
                host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
                tool_class: class,
                global_ceiling: ceiling,
                ..PolicyInput::default()
            };
            let decision = decide(&policy_input);
            assert_eq!(
                outcome(&decision),
                table(ceiling, class),
                "ceiling {ceiling:?} class {class:?}"
            );
        }
    }
}

#[test]
fn lower_host_grant_wins_over_higher_ceiling() {
    let policy_input = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Exec,
        global_ceiling: McpAccessLevel::FullyTrusted,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&policy_input), PolicyDecision::Deny(_)));
}

#[test]
fn production_hosts_are_capped_at_confirm() {
    let mut policy_input = PolicyInput {
        enabled: true,
        host_grant: HostGrant::protected(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::Exec,
        ..PolicyInput::default()
    };
    match decide(&policy_input) {
        PolicyDecision::Confirm(spec) => {
            assert!(spec.protected);
            assert!(spec.temporary_grant_eligible);
        }
        other => panic!("expected confirm, got {other:?}"),
    }
    policy_input.tool_class = ToolClass::Write;
    assert!(matches!(decide(&policy_input), PolicyDecision::Confirm(_)));
    policy_input.tool_class = ToolClass::Read;
    assert_eq!(decide(&policy_input), PolicyDecision::Allow);
    assert_eq!(
        effective_level(
            McpAccessLevel::FullyTrusted,
            McpAccessLevel::FullyTrusted,
            &ClientNarrowing::default(),
            true,
        ),
        PRODUCTION_CAP
    );
}

#[test]
fn remote_connections_deny_protected_hosts() {
    let protected = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        is_remote: true,
        host_grant: HostGrant::protected(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::Read,
        ..PolicyInput::default()
    };
    assert_eq!(
        decide(&protected),
        PolicyDecision::Deny(
            "Protected (production) hosts cannot be accessed by remote MCP clients.".to_string()
        )
    );

    let mut local = protected.clone();
    local.is_remote = false;
    assert_eq!(decide(&local), PolicyDecision::Allow);
}

#[test]
fn remote_connections_deny_session_write() {
    let session_write = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        is_remote: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::SessionWrite,
        tool_name: Some(TOOL_SEND_TO_SESSION.to_string()),
        ..PolicyInput::default()
    };
    assert_eq!(
        decide(&session_write),
        PolicyDecision::Deny("Session write is disabled for remote MCP connections.".to_string())
    );

    let mut local = session_write.clone();
    local.is_remote = false;
    assert!(matches!(decide(&local), PolicyDecision::Confirm(_)));
}

#[test]
fn remote_connections_deny_privilege_escalation_tools() {
    for tool_name in [
        "sudo_command",
        "run_sudo",
        "elevated_exec",
        "privilege_shell",
    ] {
        let remote = PolicyInput {
            enabled: true,
            host_id: Some("host-1".to_string()),
            is_remote: true,
            host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
            tool_class: ToolClass::Exec,
            tool_name: Some(tool_name.to_string()),
            capabilities: CapabilityToggles {
                sudo: true,
                ..CapabilityToggles::default()
            },
            ..PolicyInput::default()
        };
        assert_eq!(
            decide(&remote),
            PolicyDecision::Deny(
                "Privilege elevation is disabled for remote MCP connections.".to_string()
            ),
            "remote tool {tool_name} must be denied"
        );

        let mut local = remote.clone();
        local.is_remote = false;
        assert_eq!(decide(&local), PolicyDecision::Allow);
    }
}

#[test]
fn remote_connections_are_capped_at_confirm_and_ignore_temporary_grants() {
    assert_eq!(REMOTE_CAP, McpAccessLevel::Confirm);
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        for class in [ToolClass::Exec, ToolClass::Write] {
            let grant = TemporaryGrant::new("host-1", class, 100, 300)
                .expect("temporary grant should be allowed");
            let remote = PolicyInput {
                enabled: true,
                host_id: Some("host-1".to_string()),
                is_remote: true,
                host_grant: HostGrant::new(level),
                tool_class: class,
                global_ceiling: McpAccessLevel::FullyTrusted,
                temporary_grants: vec![grant],
                now_secs: 200,
                ..PolicyInput::default()
            };
            match decide(&remote) {
                PolicyDecision::Confirm(spec) => {
                    assert!(!spec.temporary_grant_eligible);
                    assert_eq!(spec.tool_class, class);
                }
                other => panic!("expected confirm for remote {level:?} {class:?}, got {other:?}"),
            }
        }
    }

    let read_only_exec = PolicyInput {
        enabled: true,
        is_remote: true,
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Exec,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&read_only_exec), PolicyDecision::Deny(_)));
    let read_only_read = PolicyInput {
        tool_class: ToolClass::Read,
        ..read_only_exec
    };
    assert_eq!(decide(&read_only_read), PolicyDecision::Allow);
}

#[test]
fn disabled_server_denies_everything() {
    let mut policy_input = input(McpAccessLevel::FullyTrusted, ToolClass::Read);
    policy_input.enabled = false;
    assert!(matches!(decide(&policy_input), PolicyDecision::Deny(_)));
}

#[test]
fn temporary_grant_allows_confirm_class_until_expiry() {
    let grant = TemporaryGrant::new("host-1", ToolClass::Exec, 1_000, 300)
        .expect("exec temporary grant should be allowed");
    let mut policy_input = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_grant: HostGrant::new(McpAccessLevel::Confirm),
        tool_class: ToolClass::Exec,
        temporary_grants: vec![grant],
        now_secs: 1_100,
        ..PolicyInput::default()
    };
    assert_eq!(decide(&policy_input), PolicyDecision::Allow);
    policy_input.now_secs = 1_300;
    assert!(matches!(decide(&policy_input), PolicyDecision::Confirm(_)));
    policy_input.now_secs = 1_100;
    policy_input.host_id = Some("host-2".to_string());
    assert!(matches!(decide(&policy_input), PolicyDecision::Confirm(_)));
}

#[test]
fn temporary_grant_never_lifts_a_deny() {
    let grant = TemporaryGrant::new("host-1", ToolClass::Exec, 0, 600)
        .expect("exec temporary grant should be allowed");
    let policy_input = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Exec,
        temporary_grants: vec![grant],
        now_secs: 10,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&policy_input), PolicyDecision::Deny(_)));
}

#[test]
fn session_access_always_requires_a_fresh_approval() {
    for class in [ToolClass::SessionRead, ToolClass::SessionWrite] {
        assert!(TemporaryGrant::new("host-1", class, 0, 600).is_err());
        let forged = TemporaryGrant {
            host_id: "host-1".to_string(),
            tool_class: class,
            expires_at_secs: 600,
        };
        let policy_input = PolicyInput {
            enabled: true,
            host_id: Some("host-1".to_string()),
            host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
            tool_class: class,
            temporary_grants: vec![forged],
            now_secs: 10,
            ..PolicyInput::default()
        };
        match decide(&policy_input) {
            PolicyDecision::Confirm(spec) => assert!(!spec.temporary_grant_eligible),
            other => panic!("expected confirm, got {other:?}"),
        }
    }
}

#[test]
fn capability_toggles_disable_their_domains() {
    let exec_off = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::Exec,
        tool_name: Some(TOOL_RUN_COMMAND.to_string()),
        capabilities: CapabilityToggles {
            exec: false,
            ..CapabilityToggles::default()
        },
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&exec_off), PolicyDecision::Deny(_)));

    let sftp_off = CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    };
    let sftp_read = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Read,
        tool_name: Some(TOOL_SFTP_READ.to_string()),
        capabilities: sftp_off,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&sftp_read), PolicyDecision::Deny(_)));

    let metrics = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Read,
        tool_name: Some(TOOL_HOST_METRICS.to_string()),
        capabilities: sftp_off,
        ..PolicyInput::default()
    };
    assert_eq!(decide(&metrics), PolicyDecision::Allow);

    let sessions_off = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::SessionRead,
        tool_name: Some("read_session".to_string()),
        capabilities: CapabilityToggles {
            sessions: false,
            ..CapabilityToggles::default()
        },
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&sessions_off), PolicyDecision::Deny(_)));

    let handoff_off = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::UiHandoff,
        tool_name: Some("stage_command".to_string()),
        capabilities: CapabilityToggles {
            ui_handoff: false,
            ..CapabilityToggles::default()
        },
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&handoff_off), PolicyDecision::Deny(_)));
}

#[test]
fn client_narrowing_can_only_tighten_access() {
    let read_only = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::Exec,
        client_narrowing: ClientNarrowing {
            max_access: Some(McpAccessLevel::ReadOnly),
            groups: Vec::new(),
        },
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&read_only), PolicyDecision::Deny(_)));

    let group_narrowed = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_group_path: Some("prod / web".to_string()),
        host_grant: HostGrant::new(McpAccessLevel::Confirm),
        tool_class: ToolClass::Read,
        client_narrowing: ClientNarrowing {
            max_access: None,
            groups: vec!["prod/web".to_string()],
        },
        ..PolicyInput::default()
    };
    assert_eq!(decide(&group_narrowed), PolicyDecision::Allow);

    let outside_group = PolicyInput {
        host_group_path: Some("staging/web".to_string()),
        ..group_narrowed
    };
    assert!(matches!(decide(&outside_group), PolicyDecision::Deny(_)));
}

fn sudo_input(level: McpAccessLevel) -> PolicyInput {
    PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_grant: HostGrant {
            access: level,
            protected: false,
            sudo_allowed: true,
        },
        tool_class: ToolClass::Exec,
        tool_name: Some(TOOL_RUN_COMMAND.to_string()),
        capabilities: CapabilityToggles {
            sudo: true,
            ..CapabilityToggles::default()
        },
        sudo_requested: true,
        ..PolicyInput::default()
    }
}

#[test]
fn sudo_requests_are_denied_for_remote_connections_first() {
    let mut remote = sudo_input(McpAccessLevel::FullyTrusted);
    remote.is_remote = true;
    remote.host_grant.protected = true;
    remote.capabilities.sudo = false;
    remote.host_grant.sudo_allowed = false;
    assert_eq!(
        decide(&remote),
        PolicyDecision::Deny("Remote MCP connections cannot use sudo elevation.".to_string())
    );
}

#[test]
fn sudo_requests_are_denied_for_protected_hosts_even_if_listed() {
    let groups = vec![group("prod", None)];
    let grants = McpGrants {
        protected_hosts: vec!["host-prod".to_string()],
        protected_groups: vec!["prod".to_string()],
        sudo_hosts: vec![
            "host-prod".to_string(),
            "host-in-prod-group".to_string(),
            "host-ok".to_string(),
        ],
        ..McpGrants::default()
    };
    let protected_host = resolve_host_grant(
        "host-prod",
        None,
        &groups,
        &grants,
        McpAccessLevel::FullyTrusted,
    );
    assert!(protected_host.protected);
    assert!(!protected_host.sudo_allowed);

    let protected_group = resolve_host_grant(
        "host-in-prod-group",
        Some("prod"),
        &groups,
        &grants,
        McpAccessLevel::FullyTrusted,
    );
    assert!(protected_group.protected);
    assert!(!protected_group.sudo_allowed);

    let allowed = resolve_host_grant(
        "host-ok",
        None,
        &groups,
        &grants,
        McpAccessLevel::FullyTrusted,
    );
    assert!(allowed.sudo_allowed);
    let unlisted = resolve_host_grant(
        "host-other",
        None,
        &groups,
        &grants,
        McpAccessLevel::FullyTrusted,
    );
    assert!(!unlisted.sudo_allowed);

    let mut protected = sudo_input(McpAccessLevel::FullyTrusted);
    protected.host_grant.protected = true;
    protected.host_grant.sudo_allowed = true;
    assert_eq!(
        decide(&protected),
        PolicyDecision::Deny(
            "Protected (production) hosts cannot use MCP sudo elevation.".to_string()
        )
    );
}

#[test]
fn sudo_requests_require_the_global_and_host_switches() {
    let mut global_off = sudo_input(McpAccessLevel::FullyTrusted);
    global_off.capabilities.sudo = false;
    assert_eq!(
        decide(&global_off),
        PolicyDecision::Deny(
            "Global MCP sudo elevation is turned off in the AI access settings.".to_string()
        )
    );

    let mut host_off = sudo_input(McpAccessLevel::FullyTrusted);
    host_off.host_grant.sudo_allowed = false;
    match decide(&host_off) {
        PolicyDecision::Deny(reason) => {
            assert!(reason.contains("not enabled for this host"), "{reason}");
            assert!(reason.contains("stage_command"), "{reason}");
        }
        other => panic!("expected deny, got {other:?}"),
    }
}

#[test]
fn sudo_requests_still_need_exec_capability_and_a_writable_host_level() {
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        assert!(
            matches!(decide(&sudo_input(level)), PolicyDecision::Deny(_)),
            "{level:?} must deny sudo"
        );
    }
    let mut exec_off = sudo_input(McpAccessLevel::FullyTrusted);
    exec_off.capabilities.exec = false;
    assert!(matches!(decide(&exec_off), PolicyDecision::Deny(_)));
}

#[test]
fn sudo_requests_always_confirm_without_temporary_grants() {
    let grant = TemporaryGrant::new("host-1", ToolClass::Exec, 0, 600)
        .expect("exec temporary grant should be allowed");
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let mut input = sudo_input(level);
        input.temporary_grants = vec![grant.clone()];
        input.now_secs = 10;
        match decide(&input) {
            PolicyDecision::Confirm(spec) => {
                assert!(spec.sudo, "{level:?} must mark the confirm as sudo");
                assert!(!spec.temporary_grant_eligible, "{level:?}");
                assert_eq!(spec.tool_class, ToolClass::Exec);
                assert!(spec.reason.contains("sudo"), "{}", spec.reason);
            }
            other => panic!("expected confirm for {level:?}, got {other:?}"),
        }
    }
    let mut normal = sudo_input(McpAccessLevel::Trusted);
    normal.sudo_requested = false;
    assert_eq!(decide(&normal), PolicyDecision::Allow);
}

fn sample_profile() -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: "6f1c".to_string(),
        name: "prod-web-1".to_string(),
        username: Some("deploy".to_string()),
        host: Some("10.0.1.21".to_string()),
        port: Some(22),
        group_path: Some("prod / web".to_string()),
        auth_method: Some("key".to_string()),
        use_jump_host: Some(true),
        jump_hosts: vec![
            "bastion.internal".to_string(),
            "bastion2.internal".to_string(),
        ],
    }
}

#[test]
fn hidden_hosts_do_not_appear() {
    let profile = sample_profile();
    let hidden = host_summary(
        &profile,
        &HostGrant::default(),
        &HostMetadata::default(),
        &HostViewOptions::default(),
    );
    assert!(hidden.is_none());

    let hidden_by_ceiling = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::FullyTrusted),
        &HostMetadata::default(),
        &HostViewOptions {
            global_ceiling: McpAccessLevel::Hidden,
            ..HostViewOptions::default()
        },
    );
    assert!(hidden_by_ceiling.is_none());
}

#[test]
fn host_summary_exposes_only_listed_fields() {
    let profile = sample_profile();
    let metadata = HostMetadata {
        distro: Some("ubuntu".to_string()),
        via_proxy: true,
    };
    let summary = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::Confirm),
        &metadata,
        &HostViewOptions::default(),
    )
    .expect("confirm grant should list the host");
    assert_eq!(summary.id, "6f1c");
    assert_eq!(summary.name, "prod-web-1");
    assert_eq!(summary.group_path.as_deref(), Some("prod/web"));
    assert_eq!(summary.address.as_deref(), Some("10.0.1.21"));
    assert_eq!(summary.port, 22);
    assert_eq!(summary.username.as_deref(), Some("deploy"));
    assert_eq!(summary.distro.as_deref(), Some("ubuntu"));
    assert_eq!(summary.via_jump_hosts, 2);
    assert!(summary.via_proxy);
    assert_eq!(summary.access, McpAccessLevel::Confirm);
    assert!(
        summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_RUN_COMMAND)
    );
    assert!(
        summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_SFTP_READ)
    );
    for tool in [TOOL_SFTP_DOWNLOAD, TOOL_SFTP_UPLOAD] {
        assert!(
            summary.allowed_tools.iter().any(|allowed| allowed == tool),
            "summary should advertise {tool}"
        );
    }

    let json = serde_json::to_string(&summary).expect("summary should serialize");
    assert!(json.contains("\"group_path\":\"prod/web\""));
    assert!(json.contains("\"via_jump_hosts\":2"));
    for forbidden in [
        "password",
        "private_key",
        "passphrase",
        "sudo_password",
        "certificate",
        "login_script",
    ] {
        assert!(
            !json.contains(forbidden),
            "outward JSON leaked {forbidden}: {json}"
        );
    }
    assert!(!json.contains("bastion"));
}

#[test]
fn host_summary_hides_addresses_and_applies_toggles() {
    let profile = sample_profile();
    let metadata = HostMetadata::default();
    let options = HostViewOptions {
        capabilities: CapabilityToggles {
            sftp: false,
            sessions: false,
            ..CapabilityToggles::default()
        },
        expose_addresses: false,
        ..HostViewOptions::default()
    };
    let summary = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::Confirm),
        &metadata,
        &options,
    )
    .expect("host should be listed");
    assert!(summary.address.is_none());
    assert!(summary.username.is_none());
    assert!(
        !summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_SFTP_READ)
    );
    assert!(
        !summary
            .allowed_tools
            .iter()
            .any(|tool| tool == "read_session")
    );
    assert!(
        summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_HOST_METRICS)
    );
    assert!(
        summary
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_RUN_COMMAND)
    );
}

#[test]
fn remote_host_view_hides_protected_hosts_and_caps_access() {
    let profile = sample_profile();
    let metadata = HostMetadata::default();
    let remote_options = HostViewOptions {
        is_remote: true,
        ..HostViewOptions::default()
    };

    let protected_remote = host_summary(
        &profile,
        &HostGrant::protected(McpAccessLevel::FullyTrusted),
        &metadata,
        &remote_options,
    );
    assert!(protected_remote.is_none());

    let local_protected = host_summary(
        &profile,
        &HostGrant::protected(McpAccessLevel::FullyTrusted),
        &metadata,
        &HostViewOptions::default(),
    )
    .expect("local protected host should still be listed");
    assert_eq!(local_protected.access, PRODUCTION_CAP);

    let remote = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::FullyTrusted),
        &metadata,
        &remote_options,
    )
    .expect("unprotected host should be listed to remote clients");
    assert_eq!(remote.access, McpAccessLevel::Confirm);
    assert!(
        remote
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_RUN_COMMAND)
    );
    assert!(
        !remote
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_SEND_TO_SESSION)
    );

    let local = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::FullyTrusted),
        &metadata,
        &HostViewOptions::default(),
    )
    .expect("local host should be listed");
    assert_eq!(local.access, McpAccessLevel::FullyTrusted);
    assert!(
        local
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_SEND_TO_SESSION)
    );

    let remote_read_only = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::ReadOnly),
        &metadata,
        &remote_options,
    )
    .expect("read-only host should be listed to remote clients");
    assert_eq!(remote_read_only.access, McpAccessLevel::ReadOnly);
    assert!(
        !remote_read_only
            .allowed_tools
            .iter()
            .any(|tool| tool == TOOL_SEND_TO_SESSION)
    );
}

#[test]
fn disabled_jump_chain_reports_zero_hops() {
    let mut profile = sample_profile();
    profile.use_jump_host = Some(false);
    let summary = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::ReadOnly),
        &HostMetadata::default(),
        &HostViewOptions::default(),
    )
    .expect("read-only grant should list the host");
    assert_eq!(summary.via_jump_hosts, 0);
}

#[test]
fn group_filter_normalizes_separators() {
    assert_eq!(normalize_group_path("prod / web"), "prod/web");
    assert_eq!(normalize_group_path(" prod // web "), "prod/web");
    assert!(group_path_matches(Some("prod / web"), "prod/web"));
    assert!(group_path_matches(Some("prod/web"), "prod / web"));
    assert!(group_path_matches(Some("prod/web/api"), "prod"));
    assert!(!group_path_matches(Some("staging/web"), "prod/web"));
    assert!(!group_path_matches(None, "prod/web"));
}

#[test]
fn filter_hosts_matches_group_query_and_hides_hidden() {
    let profile = sample_profile();
    let summary = host_summary(
        &profile,
        &HostGrant::new(McpAccessLevel::Confirm),
        &HostMetadata::default(),
        &HostViewOptions::default(),
    )
    .expect("host should be listed");
    let mut hidden = summary.clone();
    hidden.id = "hidden".to_string();
    hidden.access = McpAccessLevel::Hidden;
    let hosts = vec![summary, hidden];

    let by_group = filter_hosts(&hosts, None, Some("prod / web"));
    assert_eq!(by_group.len(), 1);
    assert_eq!(by_group[0].id, "6f1c");

    let by_query = filter_hosts(&hosts, Some("WEB-1"), None);
    assert_eq!(by_query.len(), 1);

    assert!(filter_hosts(&hosts, None, Some("staging")).is_empty());
    assert_eq!(filter_hosts(&hosts, None, None).len(), 1);
}

#[test]
fn short_secrets_are_left_alone() {
    assert_eq!(
        redact_text("root and test", &["root", "test"]),
        "root and test"
    );
    assert_eq!(redact_text("abcde", &["abcde"]), "abcde");
}

#[test]
fn exact_occurrences_of_long_secrets_are_redacted() {
    assert_eq!(
        redact_text("a secret b secret", &["secret"]),
        "a [redacted] b [redacted]"
    );
    assert_eq!(
        redact_text("abcdefgh and abcdef", &["abcdef", "abcdefgh"]),
        "[redacted] and [redacted]"
    );
    let no_secrets: [&str; 0] = [];
    assert_eq!(redact_text("nothing here", &no_secrets), "nothing here");
}

#[test]
fn multi_byte_text_and_secrets_are_redacted_without_breaking_utf8() {
    let secret = "pässwörd";
    let text = "你好 pässwörd 🚀 pässwörd";
    let redacted = redact_text(text, &[secret]);
    assert_eq!(redacted, "你好 [redacted] 🚀 [redacted]");
    assert!(redacted.contains("🚀"));
}

#[test]
fn streaming_redaction_handles_chunk_boundaries() {
    let mut redactor = StreamRedactor::new(&["topsecret", "abcdefgh"]);
    let chunks = [
        "hello top",
        "sec",
        "ret and abc",
        "defgh 你好",
        "topsec",
        "ret",
    ];
    let mut output = String::new();
    for chunk in chunks {
        output.push_str(&redactor.push(chunk));
    }
    output.push_str(&redactor.finish());
    assert_eq!(output, "hello [redacted] and [redacted] 你好[redacted]");
}

#[test]
fn streaming_redaction_flushes_short_tail() {
    let mut redactor = StreamRedactor::new(&["secret"]);
    let mut output = redactor.push("abcdef");
    output.push_str(&redactor.push("g"));
    output.push_str(&redactor.finish());
    assert_eq!(output, "abcdefg");

    let mut split = StreamRedactor::new(&["secret"]);
    let mut output = split.push("hello sec");
    output.push_str(&split.push("ret"));
    output.push_str(&split.finish());
    assert_eq!(output, "hello [redacted]");
}

fn group(id: &str, parent_id: Option<&str>) -> ProfileGroup {
    ProfileGroup {
        id: id.to_string(),
        name: id.to_string(),
        parent_id: parent_id.map(str::to_string),
    }
}

#[test]
fn host_grant_resolution_follows_host_then_nearest_group_then_default() {
    let groups = vec![
        group("root", None),
        group("child", Some("root")),
        group("leaf", Some("child")),
        group("middle", Some("root")),
        group("deep", Some("middle")),
    ];
    let grants = McpGrants {
        groups: BTreeMap::from([
            ("root".to_string(), McpAccessLevel::Confirm),
            ("child".to_string(), McpAccessLevel::ReadOnly),
        ]),
        hosts: BTreeMap::from([("host-1".to_string(), McpAccessLevel::Trusted)]),
        ..McpGrants::default()
    };

    // An explicit host grant beats every group level.
    let direct = resolve_host_grant(
        "host-1",
        Some("leaf"),
        &groups,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(direct.access, McpAccessLevel::Trusted);
    assert!(!direct.protected);

    // The nearest granted group wins over ancestors.
    let nearest = resolve_host_grant(
        "host-2",
        Some("leaf"),
        &groups,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(nearest.access, McpAccessLevel::ReadOnly);

    // A group without a grant inherits from its nearest granted ancestor.
    let inherited = resolve_host_grant(
        "host-3",
        Some("deep"),
        &groups,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(inherited.access, McpAccessLevel::Confirm);

    // No grant anywhere uses the configured default.
    let default = resolve_host_grant(
        "host-4",
        Some("leaf"),
        &groups,
        &McpGrants::default(),
        McpAccessLevel::ReadOnly,
    );
    assert_eq!(default.access, McpAccessLevel::ReadOnly);

    let ungrouped = resolve_host_grant("host-5", None, &groups, &grants, McpAccessLevel::Hidden);
    assert_eq!(ungrouped.access, McpAccessLevel::Hidden);
}

#[test]
fn host_grant_resolution_marks_protected_hosts_and_ancestor_groups() {
    let groups = vec![
        group("prod", None),
        group("web", Some("prod")),
        group("dev", None),
    ];
    let grants = McpGrants {
        groups: BTreeMap::from([("prod".to_string(), McpAccessLevel::FullyTrusted)]),
        hosts: BTreeMap::from([("host-prod".to_string(), McpAccessLevel::FullyTrusted)]),
        protected_hosts: vec!["host-prod".to_string()],
        protected_groups: vec!["prod".to_string()],
        ..McpGrants::default()
    };

    let protected_host = resolve_host_grant(
        "host-prod",
        Some("dev"),
        &groups,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(protected_host.access, McpAccessLevel::FullyTrusted);
    assert!(protected_host.protected);

    let protected_ancestor = resolve_host_grant(
        "host-web",
        Some("web"),
        &groups,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(protected_ancestor.access, McpAccessLevel::FullyTrusted);
    assert!(protected_ancestor.protected);

    let unrelated = resolve_host_grant(
        "host-dev",
        Some("dev"),
        &groups,
        &grants,
        McpAccessLevel::ReadOnly,
    );
    assert!(!unrelated.protected);
}

#[test]
fn host_grant_resolution_ignores_unknown_ids_and_survives_parent_cycles() {
    let cyclic = vec![group("a", Some("b")), group("b", Some("a"))];
    let grants = McpGrants {
        groups: BTreeMap::from([
            ("a".to_string(), McpAccessLevel::ReadOnly),
            ("missing".to_string(), McpAccessLevel::FullyTrusted),
        ]),
        protected_groups: vec!["missing".to_string()],
        ..McpGrants::default()
    };

    let from_cycle = resolve_host_grant(
        "host-1",
        Some("b"),
        &cyclic,
        &grants,
        McpAccessLevel::Hidden,
    );
    assert_eq!(from_cycle.access, McpAccessLevel::ReadOnly);
    assert!(!from_cycle.protected);

    let unknown_group = resolve_host_grant(
        "host-2",
        Some("missing"),
        &cyclic,
        &grants,
        McpAccessLevel::Confirm,
    );
    assert_eq!(unknown_group.access, McpAccessLevel::Confirm);
    assert!(!unknown_group.protected);

    let no_grant = resolve_host_grant(
        "host-3",
        Some("a"),
        &cyclic,
        &McpGrants::default(),
        McpAccessLevel::Hidden,
    );
    assert_eq!(no_grant.access, McpAccessLevel::Hidden);
}

#[test]
fn group_grant_resolution_follows_own_then_ancestor_then_default() {
    let groups = vec![
        group("root", None),
        group("child", Some("root")),
        group("leaf", Some("child")),
    ];
    let grants = McpGrants {
        groups: BTreeMap::from([
            ("root".to_string(), McpAccessLevel::Confirm),
            ("child".to_string(), McpAccessLevel::ReadOnly),
        ]),
        protected_groups: vec!["root".to_string()],
        ..McpGrants::default()
    };

    let own = resolve_group_grant("child", &groups, &grants, McpAccessLevel::Hidden);
    assert_eq!(own.access, McpAccessLevel::ReadOnly);
    assert!(own.protected);

    let inherited = resolve_group_grant("leaf", &groups, &grants, McpAccessLevel::Hidden);
    assert_eq!(inherited.access, McpAccessLevel::ReadOnly);
    assert!(inherited.protected);

    let default = resolve_group_grant("other", &groups, &grants, McpAccessLevel::Trusted);
    assert_eq!(default.access, McpAccessLevel::Trusted);
    assert!(!default.protected);
}

#[test]
fn write_tools_are_allowed_only_when_the_grant_permits_writes() {
    let capabilities = CapabilityToggles::default();
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let tools = allowed_tools(level, &capabilities);
        for write_tool in SFTP_WRITE_TOOL_NAMES {
            assert!(
                !tools.iter().any(|tool| tool == write_tool),
                "{level:?} must not allow {write_tool}"
            );
        }
    }
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let tools = allowed_tools(level, &capabilities);
        for write_tool in SFTP_WRITE_TOOL_NAMES {
            assert!(
                tools.iter().any(|tool| tool == write_tool),
                "{level:?} should allow {write_tool}"
            );
        }
    }
    let sftp_off = CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    };
    let tools = allowed_tools(McpAccessLevel::Confirm, &sftp_off);
    for write_tool in SFTP_WRITE_TOOL_NAMES {
        assert!(!tools.iter().any(|tool| tool == write_tool));
    }
    assert!(!tools.iter().any(|tool| tool == TOOL_SFTP_READ));
}

#[test]
fn sftp_transfer_tools_are_write_tools_in_host_view_and_capability_toggles() {
    let transfer_tools = [TOOL_SFTP_DOWNLOAD, TOOL_SFTP_UPLOAD];
    let capabilities = CapabilityToggles::default();
    for tool in transfer_tools {
        assert!(capabilities.allows_tool(tool), "default permits {tool}");
    }
    let sftp_off = CapabilityToggles {
        sftp: false,
        ..CapabilityToggles::default()
    };
    for tool in transfer_tools {
        assert!(!sftp_off.allows_tool(tool), "sftp off hides {tool}");
    }
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let tools = allowed_tools(level, &capabilities);
        for tool in transfer_tools {
            assert!(!tools.iter().any(|allowed| allowed == tool));
        }
    }
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let tools = allowed_tools(level, &capabilities);
        for tool in transfer_tools {
            assert!(
                tools.iter().any(|allowed| allowed == tool),
                "{level:?} should allow {tool}"
            );
        }
    }
}

#[test]
fn tunnel_write_tools_need_write_permission_and_the_tunnel_toggle() {
    let capabilities = CapabilityToggles::default();
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let tools = allowed_tools(level, &capabilities);
        for tunnel_tool in TUNNEL_WRITE_TOOL_NAMES {
            assert!(
                !tools.iter().any(|tool| tool == tunnel_tool),
                "{level:?} must not allow {tunnel_tool}"
            );
        }
    }
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let tools = allowed_tools(level, &capabilities);
        for tunnel_tool in TUNNEL_WRITE_TOOL_NAMES {
            assert!(
                tools.iter().any(|tool| tool == tunnel_tool),
                "{level:?} should allow {tunnel_tool}"
            );
        }
    }
    let tunnels_off = CapabilityToggles {
        tunnels: false,
        ..CapabilityToggles::default()
    };
    let tools = allowed_tools(McpAccessLevel::Confirm, &tunnels_off);
    for tunnel_tool in TUNNEL_WRITE_TOOL_NAMES {
        assert!(!tools.iter().any(|tool| tool == tunnel_tool));
    }
    let read_only = PolicyInput {
        enabled: true,
        host_id: Some("host-1".to_string()),
        host_grant: HostGrant::new(McpAccessLevel::ReadOnly),
        tool_class: ToolClass::Write,
        tool_name: Some(TOOL_START_TUNNEL.to_string()),
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&read_only), PolicyDecision::Deny(_)));
}

#[test]
fn ui_handoff_tools_follow_visible_hosts_and_the_ui_handoff_toggle() {
    let capabilities = CapabilityToggles::default();
    for level in [
        McpAccessLevel::ReadOnly,
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let tools = allowed_tools(level, &capabilities);
        for tool in UI_HANDOFF_TOOL_NAMES {
            assert!(
                tools.iter().any(|allowed| allowed == tool),
                "{level:?} should allow {tool}"
            );
        }
    }
    assert!(
        !allowed_tools(McpAccessLevel::Hidden, &capabilities)
            .iter()
            .any(|tool| UI_HANDOFF_TOOL_NAMES.contains(&tool.as_str()))
    );
    let handoff_off = CapabilityToggles {
        ui_handoff: false,
        ..CapabilityToggles::default()
    };
    let tools = allowed_tools(McpAccessLevel::Confirm, &handoff_off);
    for tool in UI_HANDOFF_TOOL_NAMES {
        assert!(!tools.iter().any(|allowed| allowed == tool));
    }
}

#[test]
fn session_write_tool_requires_a_write_grant_and_the_sessions_toggle() {
    let capabilities = CapabilityToggles::default();
    for level in [McpAccessLevel::Hidden, McpAccessLevel::ReadOnly] {
        let tools = allowed_tools(level, &capabilities);
        assert!(
            !tools.iter().any(|tool| tool == TOOL_SEND_TO_SESSION),
            "{level:?} must not allow send_to_session"
        );
    }
    for level in [
        McpAccessLevel::Confirm,
        McpAccessLevel::Trusted,
        McpAccessLevel::FullyTrusted,
    ] {
        let tools = allowed_tools(level, &capabilities);
        assert!(
            tools.iter().any(|tool| tool == TOOL_SEND_TO_SESSION),
            "{level:?} should advertise send_to_session"
        );
    }
    let sessions_off = CapabilityToggles {
        sessions: false,
        ..CapabilityToggles::default()
    };
    let tools = allowed_tools(McpAccessLevel::FullyTrusted, &sessions_off);
    assert!(
        !tools.iter().any(|tool| tool == TOOL_SEND_TO_SESSION),
        "sessions off must hide send_to_session"
    );
}

#[test]
fn phase3_tools_follow_the_exec_and_sessions_capability_toggles() {
    let capabilities = CapabilityToggles::default();
    assert!(capabilities.allows_tool(TOOL_RUN_COMMAND_MANY));
    assert!(capabilities.allows_tool(TOOL_SEARCH_SESSION_LOGS));

    let exec_off = CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    };
    assert!(!exec_off.allows_tool(TOOL_RUN_COMMAND_MANY));
    assert!(exec_off.allows_tool(TOOL_SEARCH_SESSION_LOGS));

    let sessions_off = CapabilityToggles {
        sessions: false,
        ..CapabilityToggles::default()
    };
    assert!(sessions_off.allows_tool(TOOL_RUN_COMMAND_MANY));
    assert!(!sessions_off.allows_tool(TOOL_SEARCH_SESSION_LOGS));

    let many_disabled = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::Exec,
        tool_name: Some(TOOL_RUN_COMMAND_MANY.to_string()),
        capabilities: exec_off,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&many_disabled), PolicyDecision::Deny(_)));

    let search_disabled = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::SessionRead,
        tool_name: Some(TOOL_SEARCH_SESSION_LOGS.to_string()),
        capabilities: sessions_off,
        ..PolicyInput::default()
    };
    assert!(matches!(decide(&search_disabled), PolicyDecision::Deny(_)));

    let search_allowed = PolicyInput {
        enabled: true,
        host_grant: HostGrant::new(McpAccessLevel::FullyTrusted),
        tool_class: ToolClass::SessionRead,
        tool_name: Some(TOOL_SEARCH_SESSION_LOGS.to_string()),
        ..PolicyInput::default()
    };
    assert!(matches!(
        decide(&search_allowed),
        PolicyDecision::Confirm(_)
    ));
}

#[test]
fn phase3_tools_are_classified_in_the_host_view() {
    let capabilities = CapabilityToggles::default();
    let trusted = allowed_tools(McpAccessLevel::Trusted, &capabilities);
    assert!(trusted.iter().any(|tool| tool == TOOL_RUN_COMMAND_MANY));
    assert!(trusted.iter().any(|tool| tool == TOOL_SEARCH_SESSION_LOGS));

    let read_only = allowed_tools(McpAccessLevel::ReadOnly, &capabilities);
    assert!(
        !read_only.iter().any(|tool| tool == TOOL_RUN_COMMAND_MANY),
        "read-only hosts must not allow run_command_many"
    );
    assert!(
        read_only
            .iter()
            .any(|tool| tool == TOOL_SEARCH_SESSION_LOGS),
        "read-only hosts should allow search_session_logs after confirmation"
    );

    let exec_off = CapabilityToggles {
        exec: false,
        ..CapabilityToggles::default()
    };
    let without_exec = allowed_tools(McpAccessLevel::FullyTrusted, &exec_off);
    assert!(
        !without_exec
            .iter()
            .any(|tool| tool == TOOL_RUN_COMMAND_MANY)
    );
    assert!(
        without_exec
            .iter()
            .any(|tool| tool == TOOL_SEARCH_SESSION_LOGS)
    );

    let sessions_off = CapabilityToggles {
        sessions: false,
        ..CapabilityToggles::default()
    };
    let without_sessions = allowed_tools(McpAccessLevel::FullyTrusted, &sessions_off);
    assert!(
        without_sessions
            .iter()
            .any(|tool| tool == TOOL_RUN_COMMAND_MANY)
    );
    assert!(
        !without_sessions
            .iter()
            .any(|tool| tool == TOOL_SEARCH_SESSION_LOGS)
    );
}

#[test]
fn pruning_hosts_never_creates_a_missing_grants_file() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let ids = vec!["host-1".to_string()];
    assert_eq!(prune_grants_for_hosts_in(dir.path(), &ids), Ok(false));
    assert!(!mcp_grants_path(dir.path()).exists());
}

#[test]
fn pruning_hosts_removes_every_host_reference_and_keeps_other_hosts() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let grants = McpGrants {
        hosts: BTreeMap::from([
            ("host-1".to_string(), McpAccessLevel::Confirm),
            ("host-2".to_string(), McpAccessLevel::ReadOnly),
        ]),
        protected_hosts: vec!["host-1".to_string(), "host-3".to_string()],
        sudo_hosts: vec!["host-1".to_string(), "host-2".to_string()],
        groups: BTreeMap::from([("group-1".to_string(), McpAccessLevel::Trusted)]),
        protected_groups: vec!["group-2".to_string()],
    };
    save_mcp_grants_in(dir.path(), &grants).expect("save grants");

    let ids = vec!["host-1".to_string()];
    assert_eq!(prune_grants_for_hosts_in(dir.path(), &ids), Ok(true));
    let pruned = load_mcp_grants_in(dir.path()).expect("load pruned grants");
    assert_eq!(
        pruned.hosts,
        BTreeMap::from([("host-2".to_string(), McpAccessLevel::ReadOnly)])
    );
    assert_eq!(pruned.protected_hosts, vec!["host-3".to_string()]);
    assert_eq!(pruned.sudo_hosts, vec!["host-2".to_string()]);
    assert_eq!(pruned.groups, grants.groups);
    assert_eq!(pruned.protected_groups, grants.protected_groups);

    assert_eq!(prune_grants_for_hosts_in(dir.path(), &ids), Ok(false));
}

#[test]
fn pruning_groups_removes_group_and_protected_group_entries() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let ids = vec!["group-1".to_string()];
    assert_eq!(prune_grants_for_groups_in(dir.path(), &ids), Ok(false));
    assert!(!mcp_grants_path(dir.path()).exists());

    let grants = McpGrants {
        groups: BTreeMap::from([
            ("group-1".to_string(), McpAccessLevel::Confirm),
            ("group-2".to_string(), McpAccessLevel::Trusted),
        ]),
        protected_groups: vec!["group-1".to_string(), "group-3".to_string()],
        hosts: BTreeMap::from([("host-1".to_string(), McpAccessLevel::ReadOnly)]),
        protected_hosts: vec!["host-2".to_string()],
        sudo_hosts: vec!["host-3".to_string()],
    };
    save_mcp_grants_in(dir.path(), &grants).expect("save grants");

    assert_eq!(prune_grants_for_groups_in(dir.path(), &ids), Ok(true));
    let pruned = load_mcp_grants_in(dir.path()).expect("load pruned grants");
    assert_eq!(
        pruned.groups,
        BTreeMap::from([("group-2".to_string(), McpAccessLevel::Trusted)])
    );
    assert_eq!(pruned.protected_groups, vec!["group-3".to_string()]);
    assert_eq!(pruned.hosts, grants.hosts);
    assert_eq!(pruned.protected_hosts, grants.protected_hosts);
    assert_eq!(pruned.sudo_hosts, grants.sudo_hosts);

    assert_eq!(prune_grants_for_groups_in(dir.path(), &ids), Ok(false));
}

#[test]
fn inherited_group_level_respects_enabled_ceiling_and_protection() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let groups = vec![
        group("prod", None),
        group("web", Some("prod")),
        group("dev", None),
    ];

    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(None)
    );

    let mut settings = McpSettings::default();
    save_mcp_settings_in(dir.path(), &settings).expect("save disabled settings");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(None)
    );

    settings.enabled = true;
    settings.access_ceiling = McpAccessLevel::Trusted;
    save_mcp_settings_in(dir.path(), &settings).expect("save enabled settings");
    let mut grants = McpGrants::default();
    save_mcp_grants_in(dir.path(), &grants).expect("save empty grants");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(None)
    );

    grants
        .groups
        .insert("prod".to_string(), McpAccessLevel::ReadOnly);
    save_mcp_grants_in(dir.path(), &grants).expect("save read-only group grant");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(Some(McpAccessLevel::ReadOnly))
    );

    grants
        .groups
        .insert("web".to_string(), McpAccessLevel::FullyTrusted);
    save_mcp_grants_in(dir.path(), &grants).expect("save fully trusted inline grant");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(Some(McpAccessLevel::Trusted))
    );

    settings.access_ceiling = McpAccessLevel::Confirm;
    save_mcp_settings_in(dir.path(), &settings).expect("save confirm ceiling");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(Some(McpAccessLevel::Confirm))
    );

    settings.access_ceiling = McpAccessLevel::FullyTrusted;
    save_mcp_settings_in(dir.path(), &settings).expect("save fully trusted ceiling");
    grants.protected_groups.push("prod".to_string());
    save_mcp_grants_in(dir.path(), &grants).expect("save protected ancestor");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(Some(PRODUCTION_CAP))
    );

    grants
        .groups
        .insert("web".to_string(), McpAccessLevel::Hidden);
    save_mcp_grants_in(dir.path(), &grants).expect("save hidden grant");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(None)
    );

    settings.enabled = false;
    save_mcp_settings_in(dir.path(), &settings).expect("save disabled settings");
    assert_eq!(
        inherited_group_mcp_level_in(dir.path(), "web", &groups),
        Ok(None)
    );
}
