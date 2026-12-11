//! Restoring the agent-resume record a saved tab carries.

use std::sync::{Arc, Mutex, mpsc};

use gpui_kit::TestAppContext;
use tterm_core::agent_status::AgentResumeSession;
use tterm_core::config::AppConfig;
use tterm_core::session_restore::workspace::{WorkspaceLoad, WorkspaceSnapshot};
use tterm_core::workspace::tab::Tab;

use super::CommandSpec;
use super::test_workspace_with_config;

/// A saved local tab carrying `resume` exactly as the workspace write stores it.
fn saved_local_tab(id: &str, resume: Option<&AgentResumeSession>) -> Tab {
    let mut connection = serde_json::json!({
        "type": "terminal",
        "terminalShell": "auto",
    });
    if let Some(resume) = resume {
        connection["agentResume"] = serde_json::to_value(resume).expect("resume record json");
    }
    serde_json::from_value(serde_json::json!({
        "id": id,
        "title": id,
        "type": "terminal",
        "connection": connection,
    }))
    .expect("saved local tab")
}

#[gpui_kit::test]
fn a_restored_agent_tab_keeps_its_resume_record_and_controller(cx: &mut TestAppContext) {
    let resume = AgentResumeSession {
        agent: "claudeCode".to_string(),
        session_id: "0b28e9a1-6998-4191-8e2b-aed9275e28ab".to_string(),
        cwd: Some("/work".to_string()),
    };
    let load = WorkspaceLoad::Readable {
        snapshot: WorkspaceSnapshot {
            tabs: vec![
                saved_local_tab("tab-1", None),
                saved_local_tab("tab-2", Some(&resume)),
            ],
            active_tab_id: Some("tab-2".to_string()),
            groups: Vec::new(),
        },
        can_save: true,
    };
    let writes = Arc::new(Mutex::new(Vec::new()));
    let (notified, _notifications) = mpsc::channel();
    // The command-marks setting keeps a test from typing the resume command
    // into a live shell; the record and the controller's state are still the
    // ones a real restart uses.
    let config = AppConfig {
        resume_agent_sessions: true,
        command_marks: false,
        ..AppConfig::default()
    };
    let (_runtime, root, visual) =
        test_workspace_with_config(cx, writes, notified, load, true, config, CommandSpec::Shell);

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        let tabs = workspace.tabs.ordered().collect::<Vec<_>>();
        assert_eq!(tabs.len(), 2);

        let ordinary = tabs[0].1;
        assert_eq!(ordinary.agent_resume(), None);
        assert!(
            ordinary.binding.is_some(),
            "the ordinary tab still starts its shell"
        );
        let ordinary_controller = ordinary
            .agent_resume_controller
            .as_ref()
            .expect("the ordinary tab captures a later agent");
        assert_eq!(
            ordinary_controller.restored_session(),
            None,
            "an ordinary tab has nothing to resume"
        );

        let agent = tabs[1].1;
        assert_eq!(agent.agent_resume(), Some(&resume));
        assert!(agent.may_resume_agent());
        assert!(
            agent.binding.is_some(),
            "the agent tab still starts its shell"
        );
        let agent_controller = agent
            .agent_resume_controller
            .as_ref()
            .expect("the restored record is handed to the resume controller");
        assert_eq!(
            agent_controller.restored_session(),
            Some(resume.clone()),
            "the controller holds the saved Claude session"
        );

        // The next workspace write must keep the agent record and must not
        // invent one for the ordinary tab.
        let snapshot = workspace
            .workspace_snapshot(cx)
            .expect("the restored workspace is savable");
        let saved_resume = |id: &str| {
            snapshot
                .tabs
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|tab| tab.connection.as_ref())
                .and_then(|connection| connection.saved_field("agentResume"))
                .cloned()
        };
        assert_eq!(saved_resume("tab-1"), None);
        assert_eq!(
            saved_resume("tab-2"),
            Some(serde_json::to_value(&resume).expect("resume record json"))
        );
        window.remove_window();
    });
}
