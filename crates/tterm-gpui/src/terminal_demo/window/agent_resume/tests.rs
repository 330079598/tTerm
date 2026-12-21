//! Unit tests for the pure capture and restore decisions.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tterm_core::agent_status::{
    AgentReport, AgentReportState, AgentResumeSession, AgentScope, AgentTrackerRegistry,
};
use tterm_core::config::AppConfig;
use tterm_core::core::agent_resume::{
    ArgvResumeRequest, build_resume_command_for_argv, resolve_resume_argv,
};
use tterm_core::workspace::tab::Tab;

use crate::terminal_demo::binding::scoped::ConnectionState;
use crate::terminal_demo::window::failed_tab::saved_agent_resume;
use crate::terminal_demo::window::session_workspace::launch::launch_for_tab;

use super::controller::{is_terminal_reply, ready_to_resume, should_resume};
use super::state::{Capture, NoticeReason, PROMPT_TIMEOUT, Restore};

fn session(agent: &str, id: &str, cwd: Option<&str>) -> AgentResumeSession {
    AgentResumeSession {
        agent: agent.to_string(),
        session_id: id.to_string(),
        cwd: cwd.map(str::to_owned),
    }
}

/// A saved local tab carrying `resume` exactly as the workspace write stores it.
fn saved_local_tab(resume: Option<serde_json::Value>) -> Tab {
    let mut connection = serde_json::json!({
        "type": "terminal",
        "terminalShell": "auto",
        "cwd": "/work",
    });
    if let Some(resume) = resume {
        connection["agentResume"] = resume;
    }
    serde_json::from_value(serde_json::json!({
        "id": "tab-1",
        "title": "Claude",
        "type": "terminal",
        "connection": connection,
    }))
    .expect("saved local tab")
}

fn report(
    agent: &str,
    state: AgentReportState,
    id: &str,
    scope: AgentScope,
    cwd: Option<&str>,
) -> AgentReport {
    AgentReport {
        agent: agent.to_string(),
        state,
        session: Some(id.to_string()),
        scope: Some(scope),
        cwd: cwd.map(str::to_owned),
    }
}

#[test]
fn only_a_restored_tab_that_may_resume_with_the_setting_on_waits() {
    assert!(should_resume(true, true, true));
    assert!(
        !should_resume(true, false, true),
        "--exec tabs never resume"
    );
    assert!(
        !should_resume(false, true, true),
        "a fresh tab has nothing to resume"
    );
    assert!(
        !should_resume(true, true, false),
        "the setting turns it off"
    );
}

#[test]
fn only_an_authenticated_ssh_shell_or_a_starting_local_shell_is_ready() {
    assert!(
        !ready_to_resume(true, ConnectionState::Connecting),
        "SSH authentication has not finished"
    );
    assert!(
        !ready_to_resume(true, ConnectionState::Reconnecting),
        "a retry has not authenticated yet"
    );
    assert!(!ready_to_resume(true, ConnectionState::Error));
    assert!(!ready_to_resume(true, ConnectionState::Disconnected));
    assert!(ready_to_resume(true, ConnectionState::Connected));

    assert!(ready_to_resume(false, ConnectionState::Connecting));
    assert!(ready_to_resume(false, ConnectionState::Connected));
    assert!(
        !ready_to_resume(false, ConnectionState::Disconnected),
        "an ended local shell has no prompt"
    );
    assert!(!ready_to_resume(false, ConnectionState::Error));
}

#[test]
fn resolves_the_supported_agents_and_rejects_others() {
    let empty = BTreeMap::new();
    for (name, expected) in [
        ("claudeCode", vec!["claude", "--resume", "{session}"]),
        ("claude", vec!["claude", "--resume", "{session}"]),
        ("codex", vec!["codex", "resume", "{session}"]),
        ("openCode", vec!["opencode", "--session", "{session}"]),
        ("opencode", vec!["opencode", "--session", "{session}"]),
        ("pi", vec!["pi", "--session-id", "{session}"]),
        ("agy", vec!["agy", "--conversation", "{session}"]),
    ] {
        assert_eq!(
            resolve_resume_argv(name, &empty),
            Some(expected.into_iter().map(str::to_string).collect()),
            "{name}"
        );
    }
    assert_eq!(resolve_resume_argv("gemini", &empty), None);
}

#[test]
fn terminal_replies_do_not_look_like_the_user_typing() {
    assert!(is_terminal_reply(b"\x1b[I"));
    assert!(is_terminal_reply(b"\x1b[O"));
    assert!(is_terminal_reply(b"\x1b[<0;1;2M"));
    assert!(is_terminal_reply(b"\x1b[M !!"));
    assert!(!is_terminal_reply(b"a"));
    assert!(!is_terminal_reply(b"\x1b[A"));
    assert!(!is_terminal_reply(b"\x1b[200~pasted"));
    assert!(!is_terminal_reply(b"\r"));
}

#[test]
fn captures_the_session_a_direct_agent_report_names() {
    let mut capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
    let change = capture.report(
        &report(
            "codex",
            AgentReportState::Processing,
            "abc-123",
            AgentScope::Direct,
            Some("/work"),
        ),
        1_000,
    );
    assert_eq!(
        change,
        Some(Some(session("codex", "abc-123", Some("/work"))))
    );
    assert_eq!(
        capture.saved().cloned(),
        Some(session("codex", "abc-123", Some("/work")))
    );
}

#[test]
fn a_shell_prompt_clears_the_saved_session_once() {
    let initial = session("claudeCode", "abc-123", Some("/work"));
    let mut capture = Capture::new(Some(initial), Some(Arc::new(AgentTrackerRegistry::new())));
    assert_eq!(capture.prompt(), Some(None));
    assert_eq!(capture.prompt(), None, "the second prompt changes nothing");
    assert_eq!(capture.saved(), None);
}

#[test]
fn ended_and_idle_reports_clear_the_saved_session() {
    let mut ended = Capture::new(
        Some(session("codex", "abc-123", Some("/work"))),
        Some(Arc::new(AgentTrackerRegistry::new())),
    );
    let change = ended.report(
        &report(
            "codex",
            AgentReportState::Ended,
            "abc-123",
            AgentScope::Direct,
            None,
        ),
        1_000,
    );
    assert_eq!(change, Some(None), "ended clears the saved session");
    assert_eq!(ended.saved(), None);

    let mut idle = Capture::new(
        Some(session("openCode", "ses_old", Some("/work"))),
        Some(Arc::new(AgentTrackerRegistry::new())),
    );
    let idle_without_session = AgentReport {
        agent: "opencode".to_string(),
        state: AgentReportState::Idle,
        session: None,
        scope: None,
        cwd: None,
    };
    assert_eq!(
        idle.report(&idle_without_session, 1_000),
        Some(None),
        "idle without a session clears the saved session"
    );
    assert_eq!(idle.saved(), None);
}

#[test]
fn idle_with_a_session_preserves_or_updates_the_saved_session() {
    let initial = session("openCode", "ses_first", Some("/work"));
    let mut capture = Capture::new(
        Some(initial.clone()),
        Some(Arc::new(AgentTrackerRegistry::new())),
    );
    let same = report(
        "opencode",
        AgentReportState::Idle,
        "ses_first",
        AgentScope::Direct,
        Some("/work"),
    );
    assert_eq!(
        capture.report(&same, 1_000),
        None,
        "the same idle session changes nothing"
    );
    assert_eq!(capture.saved(), Some(&initial));

    let next = report(
        "opencode",
        AgentReportState::Idle,
        "ses_second",
        AgentScope::Direct,
        Some("/work/next"),
    );
    let expected = session("openCode", "ses_second", Some("/work/next"));
    assert_eq!(capture.report(&next, 2_000), Some(Some(expected.clone())));
    assert_eq!(capture.saved(), Some(&expected));
}

#[test]
fn a_broadcast_for_another_tabs_session_is_ignored() {
    let registry = Arc::new(AgentTrackerRegistry::new());
    let _owner = Capture::new(
        Some(session("codex", "abc-123", Some("/work"))),
        Some(Arc::clone(&registry)),
    );
    let mut other = Capture::new(None, Some(registry));
    let change = other.report(
        &report(
            "codex",
            AgentReportState::Processing,
            "abc-123",
            AgentScope::Broadcast,
            None,
        ),
        1_000,
    );
    assert_eq!(change, None);
    assert_eq!(other.saved(), None);
}

#[test]
fn enter_claims_a_codex_broadcast_with_the_matching_directory() {
    let mut capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
    capture.set_cwd("/work".to_string());
    capture.submit(1_000);
    let change = capture.report(
        &report(
            "codex",
            AgentReportState::Processing,
            "abc-123",
            AgentScope::Broadcast,
            Some("/work"),
        ),
        1_000,
    );
    assert_eq!(
        change,
        Some(Some(session("codex", "abc-123", Some("/work"))))
    );
}

#[test]
fn a_restore_starts_disabled_unless_the_workspace_has_a_record() {
    let mut disabled = Restore::disabled();
    assert!(!disabled.is_enabled());
    assert!(!disabled.cancel());
    assert_eq!(disabled.ready(Some("bash"), true), None);
    assert!(disabled.notice().is_none());
}

#[test]
fn a_missing_shell_offers_no_manual_resume() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    let notice = restore.ready(None, true).expect("unknown shell notice");
    assert_eq!(notice.reason, NoticeReason::UnknownShell);
    assert!(!notice.enabled);
    assert!(!restore.wants_send());
    assert!(!restore.is_waiting());
}

#[test]
fn a_disabled_restore_never_shows_a_notice() {
    let mut restore = Restore::disabled();
    assert!(!restore.failed(NoticeReason::Failed, true));
    assert!(restore.notice().is_none());
}

#[test]
fn cmd_and_missing_command_marks_need_a_manual_resume() {
    for (shell, marks) in [(Some("cmd"), true), (Some("bash"), false)] {
        let mut restore = Restore::waiting(session("codex", "abc-123", None));
        let notice = restore.ready(shell, marks).expect("unavailable notice");
        assert_eq!(notice.reason, NoticeReason::Unavailable);
        assert!(notice.enabled);
        assert!(!restore.wants_send());
        assert!(!restore.is_waiting());
    }
}

#[test]
fn a_prompt_makes_a_ready_restore_send() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    assert_eq!(restore.ready(Some("/bin/zsh"), true), None);
    assert!(restore.is_waiting());
    assert!(!restore.wants_send());
    restore.prompt();
    assert!(restore.wants_send());
    assert_eq!(restore.timeout(), None, "a prompt arrived before the timer");
}

#[test]
fn a_prompt_before_a_known_shell_does_not_want_to_send() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    restore.prompt();
    assert!(
        !restore.wants_send(),
        "a prompt without an authenticated shell is not enough"
    );
    assert_eq!(restore.ready(Some("bash"), true), None);
    assert!(restore.wants_send(), "readiness completes the same prompt");
}

#[test]
fn the_first_prompt_timeout_offers_the_manual_button() {
    assert_eq!(PROMPT_TIMEOUT, Duration::from_secs(15));
    let mut restore = Restore::waiting(session("claudeCode", "abc-123", None));
    assert_eq!(restore.ready(Some("bash"), true), None);
    let notice = restore.timeout().expect("timeout notice");
    assert_eq!(notice.reason, NoticeReason::Timeout);
    assert!(notice.enabled);
    assert_eq!(restore.notice(), Some(&notice));
    assert!(!restore.wants_send());
    assert!(!restore.is_waiting());
}

#[test]
fn user_input_cancels_a_waiting_restore_or_its_notice() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    assert_eq!(restore.ready(Some("bash"), true), None);
    assert!(restore.cancel());
    assert!(!restore.cancel(), "cancelling twice changes nothing");
    assert!(restore.notice().is_none());

    let mut timed_out = Restore::waiting(session("codex", "abc-123", None));
    timed_out.ready(Some("bash"), true);
    timed_out.timeout().expect("timeout notice");
    assert!(timed_out.cancel());
    assert!(timed_out.notice().is_none());
}

#[test]
fn a_sent_restore_ignores_later_prompts_and_cancellation() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    restore.ready(Some("bash"), true);
    restore.prompt();
    restore.sent();
    assert!(!restore.wants_send());
    assert!(!restore.cancel());
    restore.prompt();
    assert!(!restore.wants_send(), "the command is only sent once");
}

#[test]
fn command_started_keeps_a_waiting_restore_from_sending() {
    let mut restore = Restore::waiting(session("codex", "abc-123", None));
    restore.ready(Some("bash"), true);
    restore.prompt();
    restore.command_started();
    assert!(!restore.wants_send());
}

#[test]
fn a_claude_report_round_trips_to_its_resume_command() {
    let session_id = "0b28e9a1-6998-4191-8e2b-aed9275e28ab";
    // A direct report is what the tab captures while Claude Code runs.
    let mut capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
    let saved = capture
        .report(
            &report(
                "claude",
                AgentReportState::Processing,
                session_id,
                AgentScope::Direct,
                Some("/work dir"),
            ),
            1_000,
        )
        .flatten()
        .expect("captured Claude session");
    assert_eq!(saved, session("claudeCode", session_id, Some("/work dir")));

    // The workspace write stores the record through the tab connection;
    // serialize the whole tab so the canonical JSON is exercised too.
    let tab = saved_local_tab(Some(
        serde_json::to_value(&saved).expect("serialize the resume record"),
    ));
    let encoded = serde_json::to_string(&tab).expect("serialize the saved tab");
    let decoded: Tab = serde_json::from_str(&encoded).expect("decode the saved tab");

    let launch = launch_for_tab(&decoded, &AppConfig::default());
    assert!(launch.is_restored());
    assert!(launch.may_resume_agent());
    let restored = saved_agent_resume(launch.saved()).expect("restored resume record");
    assert_eq!(restored, saved);
    assert!(should_resume(
        launch.is_restored(),
        launch.may_resume_agent(),
        true
    ));

    let mut restore = Restore::waiting(restored.clone());
    assert_eq!(restore.ready(Some("bash"), true), None);
    restore.prompt();
    assert!(restore.wants_send(), "a known shell at its prompt resumes");

    let shell = restore.shell().expect("detected shell");
    let argv = resolve_resume_argv(&restored.agent, &BTreeMap::new()).expect("Claude Code");
    assert_eq!(
        build_resume_command_for_argv(&ArgvResumeRequest {
            argv: &argv,
            session_id: &restored.session_id,
            cwd: restored.cwd.as_deref().unwrap_or_default(),
            shell,
        }),
        Some(
            "cd -- '/work dir' && claude '--resume' '0b28e9a1-6998-4191-8e2b-aed9275e28ab'"
                .to_string()
        )
    );
}

#[test]
fn an_opencode_report_round_trips_to_its_resume_command() {
    let session_id = "ses_d77d8b3b2ffe58atj4d8Y3NeKM";
    let cwd = "/work/opencode";
    let mut capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
    let saved = capture
        .report(
            &report(
                "opencode",
                AgentReportState::Idle,
                session_id,
                AgentScope::Direct,
                Some(cwd),
            ),
            1_000,
        )
        .flatten()
        .expect("captured OpenCode session");
    assert_eq!(saved, session("openCode", session_id, Some(cwd)));

    let tab = saved_local_tab(Some(
        serde_json::to_value(&saved).expect("serialize the resume record"),
    ));
    let encoded = serde_json::to_string(&tab).expect("serialize the saved tab");
    let decoded: Tab = serde_json::from_str(&encoded).expect("decode the saved tab");

    let launch = launch_for_tab(&decoded, &AppConfig::default());
    assert!(launch.is_restored());
    assert!(launch.may_resume_agent());
    let restored = saved_agent_resume(launch.saved()).expect("restored resume record");
    assert_eq!(restored, saved);
    assert!(should_resume(
        launch.is_restored(),
        launch.may_resume_agent(),
        true
    ));

    let argv = resolve_resume_argv(&restored.agent, &BTreeMap::new()).expect("OpenCode");
    assert_eq!(
        build_resume_command_for_argv(&ArgvResumeRequest {
            argv: &argv,
            session_id: &restored.session_id,
            cwd: restored.cwd.as_deref().unwrap_or_default(),
            shell: "bash",
        }),
        Some(format!(
            "cd -- '{cwd}' && opencode '--session' '{session_id}'"
        ))
    );
}

#[test]
fn pi_reports_round_trip_to_their_resume_commands() {
    for (session_id, report_cwd, shell_cwd) in [
        (
            "01a21adb-4f42-707b-b59d-0a7c6c4ee16b",
            "/work/pi",
            "/shell/start",
        ),
        ("pi-custom-session-42", "/work/custom pi", "/shell/start"),
    ] {
        let mut capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
        capture.set_cwd(shell_cwd.to_string());
        let saved = capture
            .report(
                &report(
                    "pi",
                    AgentReportState::Idle,
                    session_id,
                    AgentScope::Direct,
                    Some(report_cwd),
                ),
                1_000,
            )
            .flatten()
            .expect("captured Pi session");
        assert_eq!(saved, session("pi", session_id, Some(report_cwd)));

        let tab = saved_local_tab(Some(
            serde_json::to_value(&saved).expect("serialize the resume record"),
        ));
        let encoded = serde_json::to_string(&tab).expect("serialize the saved tab");
        let decoded: Tab = serde_json::from_str(&encoded).expect("decode the saved tab");

        let launch = launch_for_tab(&decoded, &AppConfig::default());
        assert!(launch.is_restored());
        assert!(launch.may_resume_agent());
        let restored = saved_agent_resume(launch.saved()).expect("restored resume record");
        assert_eq!(restored, saved);
        assert!(should_resume(
            launch.is_restored(),
            launch.may_resume_agent(),
            true
        ));

        let argv = resolve_resume_argv(&restored.agent, &BTreeMap::new()).expect("Pi");
        assert_eq!(
            build_resume_command_for_argv(&ArgvResumeRequest {
                argv: &argv,
                session_id: &restored.session_id,
                cwd: restored.cwd.as_deref().unwrap_or_default(),
                shell: "bash",
            }),
            Some(format!(
                "cd -- '{report_cwd}' && pi '--session-id' '{session_id}'"
            ))
        );
    }
}

#[test]
fn missing_or_malformed_resume_data_restores_the_tab_without_a_resume() {
    for resume in [
        serde_json::json!(null),
        serde_json::json!("claudeCode"),
        serde_json::json!({}),
        serde_json::json!({"agent": "claudeCode"}),
        serde_json::json!({"agent": "claudeCode", "sessionId": 42}),
        serde_json::json!({"agent": "claudeCode", "sessionId": "abc-123", "cwd": 7}),
        serde_json::json!({"agent": ["claudeCode"], "sessionId": "abc-123"}),
    ] {
        let tab = saved_local_tab(Some(resume.clone()));
        let launch = launch_for_tab(&tab, &AppConfig::default());
        assert!(launch.is_restored(), "{resume}");
        assert!(launch.may_resume_agent(), "{resume}");
        let restored = saved_agent_resume(launch.saved());
        assert_eq!(restored, None, "{resume}");
        assert!(
            !should_resume(restored.is_some(), launch.may_resume_agent(), true),
            "{resume}"
        );
    }

    let launch = launch_for_tab(&saved_local_tab(None), &AppConfig::default());
    assert!(launch.is_restored());
    assert!(launch.may_resume_agent());
    assert_eq!(saved_agent_resume(launch.saved()), None);
    assert_eq!(
        launch
            .connection_options()
            .expect("the ordinary local tab still opens")
            .connection_type
            .as_deref(),
        Some("terminal")
    );
}

#[test]
fn unknown_agents_and_unsafe_values_build_no_resume_command() {
    for resume in [
        session("unknown-agent", "abc-123", Some("/work")),
        session("claudeCode", "abc; rm -rf ~", Some("/work")),
        session("claudeCode", "abc-123", Some("/work\nrm -rf ~")),
    ] {
        let tab = saved_local_tab(Some(
            serde_json::to_value(&resume).expect("serialize the resume record"),
        ));
        let launch = launch_for_tab(&tab, &AppConfig::default());
        let restored = saved_agent_resume(launch.saved()).expect("well-formed saved fields");
        let command = resolve_resume_argv(&restored.agent, &BTreeMap::new()).and_then(|argv| {
            build_resume_command_for_argv(&ArgvResumeRequest {
                argv: &argv,
                session_id: &restored.session_id,
                cwd: restored.cwd.as_deref().unwrap_or_default(),
                shell: "bash",
            })
        });
        assert_eq!(command, None, "{resume:?}");
    }
}

#[test]
fn custom_agents_resume_with_their_argv() {
    let empty = BTreeMap::new();
    assert_eq!(resolve_resume_argv("gemini", &empty), None);

    let custom =
        serde_json::from_value::<tterm_core::custom_agents::CustomAgent>(serde_json::json!({
            "id": "my-agent",
            "displayName": "My Agent",
            "resumeArgv": ["my-agent", "--resume", "{session}"]
        }))
        .expect("custom agent");
    let mut custom_agents = BTreeMap::new();
    custom_agents.insert(custom.id.clone(), custom);
    let argv = resolve_resume_argv("my-agent", &custom_agents).expect("custom agent argv");
    assert_eq!(
        build_resume_command_for_argv(&ArgvResumeRequest {
            argv: &argv,
            session_id: "custom-session-9",
            cwd: "/work/custom",
            shell: "bash",
        }),
        Some("cd -- '/work/custom' && my-agent '--resume' 'custom-session-9'".to_string())
    );

    let mut custom_capture = Capture::new(None, Some(Arc::new(AgentTrackerRegistry::new())));
    custom_capture.set_custom_agents(&custom_agents);
    let custom_saved = custom_capture
        .report(
            &report(
                "my-agent",
                AgentReportState::Processing,
                "custom-session-9",
                AgentScope::Direct,
                Some("/work/custom"),
            ),
            2_000,
        )
        .flatten()
        .expect("captured custom session");
    assert_eq!(
        custom_saved,
        session("my-agent", "custom-session-9", Some("/work/custom"))
    );
}

#[test]
fn disposing_a_capture_releases_its_session_ownership() {
    let registry = Arc::new(AgentTrackerRegistry::new());
    let mut old = Capture::new(
        Some(session("codex", "abc-123", None)),
        Some(Arc::clone(&registry)),
    );
    let mut replacement = Capture::new(None, Some(registry));
    let direct = report(
        "codex",
        AgentReportState::Processing,
        "abc-123",
        AgentScope::Direct,
        Some("/work"),
    );
    assert_eq!(
        replacement.report(&direct, 1_000),
        None,
        "the old capture still owns the session"
    );

    old.dispose();

    assert_eq!(
        replacement.report(&direct, 1_001),
        Some(Some(session("codex", "abc-123", Some("/work"))))
    );
}
