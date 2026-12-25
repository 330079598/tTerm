use std::collections::BTreeMap;

use super::*;
use crate::agents::integration::json::{parse_object, to_text};
use crate::agents::integration::registry::Integration;
use crate::agents::integration::registry::find_spec;

fn hook_set(key: &str) -> HookSet {
    let spec = find_spec(key, &BTreeMap::new()).expect("built-in spec");
    match spec.integration {
        Integration::Hooks(hooks) => hooks,
        _ => panic!("{key} takes hooks"),
    }
}

const USER_SETTINGS: &str = r#"{
  "model": "opus",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "afplay /System/Library/Sounds/Glass.aiff"
          }
        ]
      }
    ],
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "~/bin/check.sh"
          }
        ]
      }
    ]
  },
  "permissions": {
    "allow": [
      "Bash(ls:*)"
    ]
  }
}
"#;

const FLAT_USER_SETTINGS: &str = r#"{
  "model": "auto",
  "tterm-agent": {
    "Stop": [
      {
        "command": "~/bin/notify.sh"
      }
    ],
    "PreInvocation": [
      {
        "command": "~/bin/check.sh"
      }
    ]
  }
}
"#;

#[test]
fn installs_next_to_the_users_hooks() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object(USER_SETTINGS).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));

    let Some(Json::Object(root)) = settings.get("hooks") else {
        panic!()
    };
    let Some(Json::Array(stop)) = root.get("Stop") else {
        panic!()
    };
    assert_eq!(stop.len(), 2);
    assert_eq!(stop[1], hooks.entry("done").unwrap());
    // Keys keep their places; new events follow the user's.
    let keys: Vec<_> = settings.keys().cloned().collect();
    assert_eq!(keys, ["model", "hooks", "permissions"]);
    let events: Vec<_> = root.keys().take(3).cloned().collect();
    assert_eq!(events, ["Stop", "PreToolUse", "UserPromptSubmit"]);
}

#[test]
fn installing_twice_changes_nothing() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object(USER_SETTINGS).unwrap();
    hooks.install(&mut settings).unwrap();
    let once = to_text(&settings);
    hooks.install(&mut settings).unwrap();
    assert_eq!(to_text(&settings), once);
}

#[test]
fn uninstall_restores_the_users_file() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object(USER_SETTINGS).unwrap();
    hooks.install(&mut settings).unwrap();
    hooks.uninstall(&mut settings);
    assert_eq!(to_text(&settings), USER_SETTINGS);
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
}

#[test]
fn uninstall_drops_the_hooks_section_it_created() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object("{\"model\": \"opus\"}").unwrap();
    hooks.install(&mut settings).unwrap();
    hooks.uninstall(&mut settings);
    assert_eq!(to_text(&settings), "{\n  \"model\": \"opus\"\n}\n");
}

#[test]
fn uninstall_keeps_empty_sections_the_user_wrote() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object("{\"hooks\": {\"Stop\": []}}").unwrap();
    hooks.uninstall(&mut settings);
    assert_eq!(
        to_text(&settings),
        "{\n  \"hooks\": {\n    \"Stop\": []\n  }\n}\n"
    );
}

#[test]
fn a_changed_or_partial_install_is_outdated() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object("{}").unwrap();
    hooks.install(&mut settings).unwrap();
    let Some(Json::Object(root)) = settings.get_mut("hooks") else {
        panic!()
    };
    root.shift_remove("Elicitation");
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));

    hooks.install(&mut settings).unwrap();
    let Some(Json::Object(root)) = settings.get_mut("hooks") else {
        panic!()
    };
    let Some(Json::Array(stop)) = root.get_mut("Stop") else {
        panic!()
    };
    stop[0] = hooks.entry("processing").unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));
}

#[test]
fn refuses_hooks_it_cannot_extend() {
    let hooks = hook_set("claudeCode");
    let mut settings = parse_object("{\"hooks\": []}").unwrap();
    assert!(hooks.install(&mut settings).is_err());
    let mut settings = parse_object("{\"hooks\": {\"Stop\": {}}}").unwrap();
    assert!(hooks.install(&mut settings).is_err());
    assert_eq!(
        to_text(&settings),
        "{\n  \"hooks\": {\n    \"Stop\": {}\n  }\n}\n"
    );
}

#[test]
fn hooks_without_scoped_session_and_cwd_are_outdated_for_both_agents() {
    for hooks in [hook_set("claudeCode"), hook_set("codex")] {
        let mut settings = hooks.preview().unwrap();
        let Some(Json::Object(events)) = settings.get_mut("hooks") else {
            panic!()
        };
        for entries in events.values_mut() {
            let Json::Array(entries) = entries else {
                panic!()
            };
            let Json::Object(group) = &mut entries[0] else {
                panic!()
            };
            let Some(Json::Array(handlers)) = group.get_mut("hooks") else {
                panic!()
            };
            let Json::Object(handler) = &mut handlers[0] else {
                panic!()
            };
            handler.insert(
                "command".to_string(),
                Json::String("printf '\\033]777;tterm-agent;codex;done\\007'".to_string()),
            );
        }
        assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));
        hooks.install(&mut settings).unwrap();
        assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));
    }
}

#[test]
fn flat_commands_install_beside_the_users_hooks() {
    let hooks = hook_set("agy");
    let mut settings = parse_object(FLAT_USER_SETTINGS).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));
    assert!(!settings.contains_key("version"));

    let Some(Json::Object(root)) = settings.get("tterm-agent") else {
        panic!()
    };
    let Some(Json::Array(stop)) = root.get("Stop") else {
        panic!()
    };
    assert_eq!(stop.len(), 2);
    assert_eq!(
        stop[0],
        Json::Object(parse_object("{\"command\":\"~/bin/notify.sh\"}").unwrap())
    );
    assert_eq!(stop[1], hooks.entry("done").unwrap());
    let Some(Json::Array(processing)) = root.get("PreInvocation") else {
        panic!()
    };
    assert_eq!(processing.len(), 2);
}

#[test]
fn flat_commands_keep_an_existing_version_and_are_idempotent() {
    let hooks = hook_set("agy");
    let mut settings = parse_object("{\"version\": 3}").unwrap();
    hooks.install(&mut settings).unwrap();
    assert_eq!(
        settings.get("version"),
        Some(&Json::Number(serde_json::Number::from(3)))
    );
    let once = to_text(&settings);
    hooks.install(&mut settings).unwrap();
    assert_eq!(to_text(&settings), once);
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));
}

#[test]
fn flat_commands_detect_outdated_and_uninstall_preserving_user_hooks() {
    let hooks = hook_set("agy");
    let mut settings = parse_object(FLAT_USER_SETTINGS).unwrap();
    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));

    let Some(Json::Object(root)) = settings.get_mut("tterm-agent") else {
        panic!()
    };
    root.shift_remove("SessionStart");
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));
    hooks.install(&mut settings).unwrap();

    hooks.uninstall(&mut settings);
    let expected = parse_object(FLAT_USER_SETTINGS).unwrap();
    assert_eq!(to_text(&settings), to_text(&expected));
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
}

#[test]
fn flat_commands_remove_the_hooks_section_they_created_and_leave_the_rest() {
    let hooks = hook_set("agy");
    let mut settings = parse_object("{\"model\": \"auto\"}").unwrap();
    hooks.install(&mut settings).unwrap();
    hooks.uninstall(&mut settings);
    assert_eq!(to_text(&settings), "{\n  \"model\": \"auto\"\n}\n");
}

const AGY_USER_SETTINGS: &str = r#"{
  "model": "auto",
  "tterm-agent": {
    "Stop": [
      {
        "type": "command",
        "command": "~/bin/notify.sh"
      }
    ]
  },
  "other-tool": {
    "Stop": [
      {
        "type": "command",
        "command": "~/bin/other.sh"
      }
    ]
  }
}
"#;

#[test]
fn antigravity_hooks_install_beside_named_hooks_detect_outdated_and_uninstall_cleanly() {
    let hooks = hook_set("agy");
    assert_eq!(hooks.root_key, "tterm-agent");
    let mut settings = parse_object(AGY_USER_SETTINGS).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));
    assert!(!settings.contains_key("version"));

    let Some(Json::Object(root)) = settings.get("tterm-agent") else {
        panic!()
    };
    let Some(Json::Array(stop)) = root.get("Stop") else {
        panic!()
    };
    assert_eq!(stop.len(), 2);
    assert_eq!(stop[1], hooks.entry("done").unwrap());
    let Some(Json::Object(handler)) = stop.last() else {
        panic!()
    };
    assert_eq!(handler.get("type").and_then(Json::as_str), Some("command"));
    assert!(root.contains_key("SessionStart"));
    assert!(root.contains_key("PreInvocation"));

    let Some(Json::Object(root)) = settings.get_mut("tterm-agent") else {
        panic!()
    };
    root.shift_remove("PreInvocation");
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));
    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));

    hooks.uninstall(&mut settings);
    assert_eq!(to_text(&settings), AGY_USER_SETTINGS);
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));

    let mut only_other = parse_object(
        r#"{"other-tool": {"Stop": [{"type": "command", "command": "~/bin/other.sh"}]}}"#,
    )
    .unwrap();
    let original = to_text(&only_other);
    hooks.install(&mut only_other).unwrap();
    assert!(only_other.contains_key("tterm-agent"));
    hooks.uninstall(&mut only_other);
    assert!(!only_other.contains_key("tterm-agent"));
    assert_eq!(to_text(&only_other), original);
}

#[test]
fn a_handler_with_only_a_command_windows_is_recognized_updated_and_uninstalled() {
    let hooks = hook_set("codex");
    let original = r#"{
  "model": "auto",
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "commandWindows": "C:\\Program Files\\tTerm\\tTerm.exe --agent-report codex done"
          }
        ]
      }
    ]
  }
}
"#;
    let mut settings = parse_object(original).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Outdated));

    hooks.install(&mut settings).unwrap();
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::Installed));
    let Some(Json::Object(root)) = settings.get("hooks") else {
        panic!()
    };
    let Some(Json::Array(stop)) = root.get("Stop") else {
        panic!()
    };
    assert_eq!(stop.len(), 1);
    assert_eq!(stop[0], hooks.entry("done").unwrap());

    hooks.uninstall(&mut settings);
    assert_eq!(hooks.state(&settings), Ok(IntegrationState::NotInstalled));
    let expected = parse_object("{\n  \"model\": \"auto\"\n}\n").unwrap();
    assert_eq!(to_text(&settings), to_text(&expected));
}
