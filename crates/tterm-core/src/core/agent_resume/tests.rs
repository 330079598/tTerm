use super::*;

fn agent_request<'a>(
    agent: ResumeAgent,
    shell: &'a str,
    cwd: &'a str,
    session_id: &'a str,
) -> ResumeRequest<'a> {
    ResumeRequest {
        agent,
        session_id,
        cwd,
        shell,
    }
}

fn request<'a>(shell: &'a str, cwd: &'a str, session_id: &'a str) -> ResumeRequest<'a> {
    agent_request(ResumeAgent::ClaudeCode, shell, cwd, session_id)
}

#[test]
fn builds_posix_commands_for_each_shell() {
    for shell in ["bash", "zsh", "sh", "/bin/bash", "-zsh"] {
        let command = build_resume_command(&request(shell, "/work dir/o'neil", "abc-123"));
        assert_eq!(
            command,
            Some("cd -- '/work dir/o'\\''neil' && claude --resume 'abc-123'".to_string())
        );
    }
    let fish = build_resume_command(&request("fish", "/工作/$tick`", "abc-123"));
    assert_eq!(
        fish,
        Some("cd -- '/工作/$tick`' && claude --resume 'abc-123'".to_string())
    );
}

#[test]
fn builds_power_shell_commands_with_literal_arguments() {
    let command = build_resume_command(&ResumeRequest {
        agent: ResumeAgent::Codex,
        session_id: "abc-123",
        cwd: r"C:\Users\A B\O'Neil$`%",
        shell: "pwsh.exe",
    });
    assert_eq!(
        command,
        Some(
            "Set-Location -LiteralPath 'C:\\Users\\A B\\O''Neil$`%'; if ($?) { codex resume 'abc-123' }"
                .to_string()
        )
    );
}

#[test]
fn fish_quotes_backslashes_and_single_quotes_as_one_literal_argument() {
    let command = build_resume_command(&request("fish", "/工作/a\\' $`% dir", "abc-123"));
    assert_eq!(
        command,
        Some("cd -- '/工作/a\\\\\\' $`% dir' && claude --resume 'abc-123'".to_string())
    );
}

#[test]
fn quotes_special_directories_for_every_unix_shell() {
    for shell in ["bash", "zsh", "sh"] {
        assert_eq!(
            build_resume_command(&request(shell, "/工作/space ' $`%\\dir", "abc-123")),
            Some("cd -- '/工作/space '\\'' $`%\\dir' && claude --resume 'abc-123'".to_string())
        );
    }
}

#[test]
fn builds_cmd_commands_and_rejects_cmd_metacharacters() {
    let command = build_resume_command(&request("cmd.exe", r"C:\Work Folder\中文", "abc-123"));
    assert_eq!(
        command,
        Some(r#"cd /d "C:\Work Folder\中文" && claude --resume abc-123"#.to_string())
    );
    for cwd in [r"C:\%PATH%", r"C:\a&b", "C:\\a\nb"] {
        assert!(build_resume_command(&request("cmd", cwd, "abc-123")).is_none());
    }
}

#[test]
fn builds_open_code_resume_commands_for_every_shell() {
    let session = "ses_d77d8b3b2ffe58atj4d8Y3NeKM";
    for shell in ["bash", "zsh", "sh", "fish"] {
        assert_eq!(
            build_resume_command(&agent_request(
                ResumeAgent::OpenCode,
                shell,
                "/work dir",
                session
            )),
            Some(format!(
                "cd -- '/work dir' && opencode --session '{session}'"
            )),
            "{shell}"
        );
    }
    assert_eq!(
        build_resume_command(&agent_request(
            ResumeAgent::OpenCode,
            "pwsh",
            r"C:\work",
            session
        )),
        Some(format!(
            "Set-Location -LiteralPath 'C:\\work'; if ($?) {{ opencode --session '{session}' }}"
        ))
    );
    assert_eq!(
        build_resume_command(&agent_request(
            ResumeAgent::OpenCode,
            "cmd.exe",
            r"C:\work",
            session
        )),
        Some(format!(
            r#"cd /d "C:\work" && opencode --session {session}"#
        ))
    );
}

#[test]
fn builds_pi_resume_commands_for_uuids_and_custom_ids() {
    for session in ["01a12490-4b68-76d0-9c6b-7f2f8a5c1e3d", "work.session_1"] {
        for shell in ["bash", "zsh", "sh", "fish"] {
            assert_eq!(
                build_resume_command(&agent_request(ResumeAgent::Pi, shell, "/work dir", session)),
                Some(format!("cd -- '/work dir' && pi --session-id '{session}'")),
                "{session} {shell}"
            );
        }
        assert_eq!(
            build_resume_command(&agent_request(
                ResumeAgent::Pi,
                "powershell",
                r"C:\work",
                session
            )),
            Some(format!(
                "Set-Location -LiteralPath 'C:\\work'; if ($?) {{ pi --session-id '{session}' }}"
            ))
        );
        assert_eq!(
            build_resume_command(&agent_request(ResumeAgent::Pi, "cmd", r"C:\work", session)),
            Some(format!(r#"cd /d "C:\work" && pi --session-id {session}"#))
        );
    }
}

#[test]
fn deserializes_each_supported_resume_agent() {
    for (value, agent) in [
        ("\"claudeCode\"", ResumeAgent::ClaudeCode),
        ("\"codex\"", ResumeAgent::Codex),
        ("\"openCode\"", ResumeAgent::OpenCode),
        ("\"opencode\"", ResumeAgent::OpenCode),
        ("\"pi\"", ResumeAgent::Pi),
    ] {
        assert_eq!(
            serde_json::from_str::<ResumeAgent>(value).ok(),
            Some(agent),
            "{value}"
        );
    }
}

#[test]
fn builds_antigravity_resume_commands_for_every_shell() {
    let empty = BTreeMap::new();
    let argv = resolve_resume_argv("agy", &empty).expect("Antigravity CLI");
    let session = "conv-123";
    for shell in ["bash", "zsh", "fish"] {
        let request = argv_request(&argv, "/work dir", session, shell);
        assert_eq!(
            build_resume_command_for_argv(&request),
            Some("cd -- '/work dir' && agy '--conversation' 'conv-123'".to_string()),
            "{shell}"
        );
    }
    let powershell = argv_request(&argv, r"C:\work", session, "pwsh");
    assert_eq!(
        build_resume_command_for_argv(&powershell),
        Some(
            "Set-Location -LiteralPath 'C:\\work'; if ($?) { agy '--conversation' 'conv-123' }"
                .to_string()
        )
    );
    let cmd = argv_request(&argv, r"C:\work", session, "cmd");
    assert_eq!(
        build_resume_command_for_argv(&cmd),
        Some(r#"cd /d "C:\work" && agy "--conversation" "conv-123""#.to_string())
    );
}

#[test]
fn rejects_tampered_ids_directories_and_shells() {
    assert!(build_resume_command(&request("bash", "/safe", "; rm -rf ~")).is_none());
    assert!(build_resume_command(&request("bash", "/safe\nrm -rf ~", "abc-123")).is_none());
    assert!(build_resume_command(&request("unknown", "/safe", "abc-123")).is_none());
    assert!(build_resume_command(&request("bash", "/safe", "")).is_none());
    for id in [
        "-flag",
        "abc_",
        ".hidden",
        "a..b",
        "a/b",
        "a b",
        "a; rm -rf ~",
        "flag",
    ] {
        let accepted = id == "flag";
        assert_eq!(
            build_resume_command(&request("bash", "/safe", id)).is_some(),
            accepted,
            "{id:?}"
        );
    }
}

#[test]
fn powershell_doubles_every_apostrophe_delimiter() {
    for quote in ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let cwd = format!("C:\\x{quote}; calc; {quote}");
        assert_eq!(
            quote_powershell(&cwd),
            format!("'C:\\x{quote}{quote}; calc; {quote}{quote}'")
        );
        assert_eq!(
            build_resume_command(&request("pwsh", &cwd, "abc-123")),
            Some(format!(
                "Set-Location -LiteralPath 'C:\\x{quote}{quote}; calc; {quote}{quote}'; if ($?) {{ claude --resume 'abc-123' }}"
            ))
        );
    }
    assert_eq!(quote_powershell("C:\\John’s files"), "'C:\\John’’s files'");
}

#[test]
fn other_shells_keep_unicode_quote_lookalikes_literal() {
    let cwd = "John‘s ’ ‚ ‛ “ ” ＇ ＂ files";
    assert_eq!(quote_posix(cwd), format!("'{cwd}'"));
    assert_eq!(quote_fish(cwd), format!("'{cwd}'"));
    assert_eq!(quote_cmd(cwd), Some(format!("\"{cwd}\"")));
}

#[cfg(windows)]
#[test]
fn powershell_parser_keeps_curly_quote_injections_inside_the_path_argument() {
    for cwd in [
        "C:\\x‘; calc; ‘",
        "C:\\x’; calc; ’",
        "C:\\x‚; calc; ‚",
        "C:\\x‛; calc; ‛",
        "C:\\John’s files",
    ] {
        let command = build_resume_command(&request("powershell", cwd, "abc-123")).unwrap();
        // Parse only. Never evaluate the generated command or its malicious directory.
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", r#"
$tokens = $null; $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseInput($env:TTERM_TEST_COMMAND, [ref]$tokens, [ref]$errors)
if ($errors.Count -ne 0 -or $ast.EndBlock.Statements.Count -ne 2) { exit 1 }
$elements = $ast.EndBlock.Statements[0].PipelineElements[0].CommandElements
if ($elements.Count -ne 3 -or $elements[2].Value -cne $env:TTERM_TEST_CWD) { exit 2 }
"#])
            .env("TTERM_TEST_COMMAND", command)
            .env("TTERM_TEST_CWD", cwd)
            .output()
            .unwrap();
        assert!(output.status.success(), "{cwd}: {output:?}");
    }
}

fn custom_agent(argv: &[&str]) -> CustomAgent {
    CustomAgent {
        id: "my-agent".to_string(),
        display_name: "My Agent".to_string(),
        icon: String::new(),
        color: String::new(),
        executables: Vec::new(),
        packages: Vec::new(),
        headless_subcommands: Vec::new(),
        headless_flags: Vec::new(),
        value_options: Vec::new(),
        reports_stops: false,
        prefer_report_cwd: false,
        resume_argv: argv.iter().map(|value| (*value).to_string()).collect(),
        integration: None,
    }
}

#[test]
fn resolves_builtin_and_custom_resume_argv() {
    let empty = BTreeMap::new();
    for (agent, expected) in [
        ("claude", vec!["claude", "--resume", "{session}"]),
        ("claudeCode", vec!["claude", "--resume", "{session}"]),
        ("codex", vec!["codex", "resume", "{session}"]),
        ("opencode", vec!["opencode", "--session", "{session}"]),
        ("openCode", vec!["opencode", "--session", "{session}"]),
        ("pi", vec!["pi", "--session-id", "{session}"]),
        ("agy", vec!["agy", "--conversation", "{session}"]),
    ] {
        assert_eq!(
            resolve_resume_argv(agent, &empty),
            Some(expected.iter().map(|v| (*v).to_string()).collect()),
            "{agent}"
        );
    }
    assert_eq!(resolve_resume_argv("gemini", &empty), None);
    assert_eq!(resolve_resume_argv("cursor", &empty), None);
    assert_eq!(resolve_resume_argv("my-agent", &empty), None);

    let mut custom = BTreeMap::new();
    let agent = custom_agent(&["my-agent", "--resume", "{session}"]);
    custom.insert(agent.id.clone(), agent);
    assert_eq!(
        resolve_resume_argv("my-agent", &custom),
        Some(
            ["my-agent", "--resume", "{session}"]
                .iter()
                .map(|v| (*v).to_string())
                .collect()
        )
    );

    for argv in [
        &[][..],
        &["my-agent", "--resume"][..],
        &["my;agent", "--resume", "{session}"][..],
        &["my agent", "--resume", "{session}"][..],
    ] {
        let mut bad = BTreeMap::new();
        let agent = custom_agent(argv);
        bad.insert(agent.id.clone(), agent);
        assert_eq!(resolve_resume_argv("my-agent", &bad), None, "{argv:?}");
    }
}

fn argv_request<'a>(
    argv: &'a [String],
    cwd: &'a str,
    session_id: &'a str,
    shell: &'a str,
) -> ArgvResumeRequest<'a> {
    ArgvResumeRequest {
        argv,
        session_id,
        cwd,
        shell,
    }
}

fn custom_argv(tokens: &[&str]) -> Vec<String> {
    tokens.iter().map(|token| (*token).to_string()).collect()
}

#[test]
fn builds_quoted_argv_commands_for_every_shell() {
    let argv = custom_argv(&["my-agent", "--resume", "{session}"]);
    for shell in ["bash", "zsh", "sh"] {
        let request = argv_request(&argv, "/work dir", "abc-123", shell);
        assert_eq!(
            build_resume_command_for_argv(&request),
            Some("cd -- '/work dir' && my-agent '--resume' 'abc-123'".to_string()),
            "{shell}"
        );
    }
    let fish =
        build_resume_command_for_argv(&argv_request(&argv, "/工作/a\\'b", "abc-123", "fish"));
    assert_eq!(
        fish,
        Some("cd -- '/工作/a\\\\\\'b' && my-agent '--resume' 'abc-123'".to_string())
    );
    let powershell = build_resume_command_for_argv(&argv_request(
        &argv,
        r"C:\Users\O'Neil",
        "abc-123",
        "pwsh.exe",
    ));
    assert_eq!(
        powershell,
        Some(
            "Set-Location -LiteralPath 'C:\\Users\\O''Neil'; if ($?) { my-agent '--resume' 'abc-123' }"
                .to_string()
        )
    );
    let cmd = build_resume_command_for_argv(&argv_request(
        &argv,
        r"C:\Work Folder",
        "abc-123",
        "cmd.exe",
    ));
    assert_eq!(
        cmd,
        Some(r#"cd /d "C:\Work Folder" && my-agent "--resume" "abc-123""#.to_string())
    );
}

#[test]
fn quotes_special_arguments_for_each_shell_and_rejects_injection() {
    let argv = custom_argv(&["my-agent", "--resume", "{session}", "a b'$`\\"]);
    let posix = build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "bash"));
    assert_eq!(
        posix,
        Some("cd -- '/safe' && my-agent '--resume' 'abc-123' 'a b'\\''$`\\'".to_string())
    );
    let fish = build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "fish"));
    assert!(fish.is_some());
    let powershell =
        build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "pwsh"));
    assert!(powershell.is_some());
    let cmd = build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "cmd"));
    assert!(cmd.is_some(), "no cmd metacharacters in the payload");

    for bad_argv in [
        custom_argv(&["my;agent", "--resume", "{session}"]),
        custom_argv(&["my agent", "--resume", "{session}"]),
        custom_argv(&["my-agent", "--resume"]),
        custom_argv(&["my-agent", "", "{session}"]),
    ] {
        for shell in ["bash", "fish", "pwsh", "cmd"] {
            assert!(
                build_resume_command_for_argv(&argv_request(&bad_argv, "/safe", "abc-123", shell))
                    .is_none(),
                "{shell} {bad_argv:?}"
            );
        }
    }
    for (cwd, session) in [
        ("/bad\nline", "abc-123"),
        ("/bad", "; rm -rf ~"),
        ("/bad", "a..b"),
    ] {
        assert!(
            build_resume_command_for_argv(&argv_request(&argv, cwd, session, "bash")).is_none()
        );
    }
    let cmd_meta = custom_argv(&["my-agent", "--resume", "{session}", "%PATH%"]);
    assert!(
        build_resume_command_for_argv(&argv_request(&cmd_meta, "/safe", "abc-123", "cmd"))
            .is_none()
    );
}

#[test]
fn quotes_an_executable_with_a_backslash_for_posix_and_cmd() {
    let argv = custom_argv(&[r"C:\tools\my-agent", "--resume", "{session}"]);
    assert_eq!(
        build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "bash")),
        Some(r"cd -- '/safe' && 'C:\tools\my-agent' '--resume' 'abc-123'".to_string())
    );
    assert_eq!(
        build_resume_command_for_argv(&argv_request(&argv, "/safe", "abc-123", "cmd")),
        Some(r#"cd /d "/safe" && "C:\tools\my-agent" "--resume" "abc-123""#.to_string())
    );
}

#[test]
fn powershell_uses_the_call_operator_for_quoted_programs() {
    let argv = custom_argv(&[r"C:\Users\me\bin\agent.exe", "--resume", "{session}"]);
    let request = argv_request(&argv, r"C:\work", "abc-123", "powershell.exe");
    assert_eq!(
        build_resume_command_for_argv(&request),
        Some(
            "Set-Location -LiteralPath 'C:\\work'; if ($?) { & 'C:\\Users\\me\\bin\\agent.exe' '--resume' 'abc-123' }"
                .to_string()
        )
    );
}

#[test]
fn cmd_double_quotes_a_program_containing_a_comma() {
    let argv = custom_argv(&["my,agent", "--resume", "{session}"]);
    let request = argv_request(&argv, r"C:\work", "abc-123", "cmd.exe");
    assert_eq!(
        build_resume_command_for_argv(&request),
        Some(r#"cd /d "C:\work" && "my,agent" "--resume" "abc-123""#.to_string())
    );
}
