use super::*;

fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn parses_required_and_optional_flags() {
    let report = parse_args(&args(&[
        "codex",
        "done",
        "--session",
        "abc-123",
        "--cwd",
        "/work dir",
        "--process",
        "codex",
        "--json-stdout",
    ]))
    .unwrap();
    assert_eq!(report.agent, "codex");
    assert_eq!(report.state, "done");
    assert_eq!(report.session.as_deref(), Some("abc-123"));
    assert_eq!(report.cwd.as_deref(), Some("/work dir"));
    assert_eq!(report.process.as_deref(), Some("codex"));
    assert!(report.json_stdout);
}

#[test]
fn rejects_missing_unknown_and_unsafe_arguments() {
    for values in [
        vec![],
        vec!["codex"],
        vec!["Bad", "done"],
        vec!["codex", "sleeping"],
        vec!["codex", "done", "--unknown"],
        vec!["codex", "done", "--session"],
        vec!["codex", "done", "--cwd"],
        vec!["codex", "done", "--process"],
        vec!["codex", "done", "--session", "bad; rm -rf ~"],
        vec!["codex", "done", "--session", "a..b"],
        vec!["codex", "done", "--cwd", "/bad\nline"],
        vec!["codex", "done", "--process", "bad\\name"],
    ] {
        assert_eq!(parse_args(&args(&values)), Err(2), "{values:?}");
    }
}

#[test]
fn reads_stdin_metadata_safely() {
    let metadata = parse_metadata(br#"{"session_id":"abc-123","cwd":"C:\\work dir"}"#);
    assert_eq!(metadata.session.as_deref(), Some("abc-123"));
    assert_eq!(metadata.cwd.as_deref(), Some("C:\\work dir"));
    assert_eq!(
        parse_metadata(br#"{"session_id":"abc_1.2","cwd":"/ok"}"#)
            .session
            .as_deref(),
        Some("abc_1.2")
    );
    for (input, has_session, has_cwd) in [
        (
            br#"{"session_id":"abc; rm -rf ~","cwd":"/safe"}"#.as_slice(),
            false,
            true,
        ),
        (
            br#"{"session_id":"a..b","cwd":"/safe"}"#.as_slice(),
            false,
            true,
        ),
        (
            br#"{"session_id":"abc-123","cwd":"/bad\nline"}"#.as_slice(),
            true,
            false,
        ),
        (b"{".as_slice(), false, false),
    ] {
        let metadata = parse_metadata(input);
        assert_eq!(metadata.session.is_some(), has_session);
        assert_eq!(metadata.cwd.is_some(), has_cwd);
    }
}

#[test]
fn formats_sequences_with_session_scope_and_encoded_cwd() {
    assert_eq!(
        format_sequence("codex", "done", None, None, None),
        "\x1b]777;tterm-agent;codex;done\x07"
    );
    assert_eq!(
        format_sequence(
            "codex",
            "done",
            Some("abc-123"),
            Some("direct"),
            Some("/work dir")
        ),
        "\x1b]777;tterm-agent;codex;done;abc-123;direct;%2Fwork%20dir\x07"
    );
    assert_eq!(
        format_sequence("codex", "done", Some("abc-123"), Some("broadcast"), None),
        "\x1b]777;tterm-agent;codex;done;abc-123;broadcast;\x07"
    );
}

#[test]
fn wraps_sequences_for_tmux_passthrough() {
    let sequence = format_sequence("codex", "done", Some("abc-123"), Some("direct"), None);
    assert_eq!(wrap_tmux(&sequence, false), sequence);
    assert_eq!(
        wrap_tmux(&sequence, true),
        format!("\x1bPtmux;\x1b{sequence}\x1b\\")
    );
}

#[test]
fn walks_the_process_table_like_the_hooks() {
    let direct = "10 100 ?? zsh\n\
                  100 200 ttys001 codex\n\
                  200 1 ttys001 -zsh\n\
                  300 1 ttys002 /opt/bin/codex\n";
    assert_eq!(
        tty_targets(10, "codex", direct),
        [("ttys001".to_string(), false)]
    );

    let nearest = "10 100 ?? zsh\n\
                   100 200 ttys001 codex\n\
                   200 1 ttys001 -zsh\n\
                   300 1 ttys002 codex\n";
    assert_eq!(
        tty_targets(10, "codex", nearest),
        [("ttys001".to_string(), false)]
    );

    let server = "10 100 ?? zsh\n\
                  100 1 ?? /Users/me/bin/codex\n\
                  300 400 ttys002 codex\n\
                  400 1 ttys002 -zsh\n\
                  500 600 pts/3 codex\n";
    assert_eq!(
        tty_targets(10, "codex", server),
        [("pts/3".to_string(), true), ("ttys002".to_string(), true)]
    );

    let unrelated = "10 1 ?? zsh\n\
                     20 1 ttys003 codex\n";
    assert!(tty_targets(10, "agy", unrelated).is_empty());
    let invalid_tty = "10 100 ?? zsh\n\
                       100 1 ../bad codex\n";
    assert!(tty_targets(10, "codex", invalid_tty).is_empty());
}

#[test]
fn reads_antigravity_conversation_ids_with_the_same_fallback_order() {
    let metadata = parse_metadata(
        br#"{"rootConversationId":"root-1","conversationId":"conv-1","cwd":"/work"}"#,
    );
    assert_eq!(metadata.session.as_deref(), Some("root-1"));
    assert_eq!(metadata.cwd.as_deref(), Some("/work"));
    assert_eq!(
        parse_metadata(br#"{"conversationId":"conv-1","cwd":"/work"}"#)
            .session
            .as_deref(),
        Some("conv-1")
    );
    assert_eq!(
        parse_metadata(
            br#"{"session_id":"sess-1","rootConversationId":"root-1","conversationId":"conv-1"}"#
        )
        .session
        .as_deref(),
        Some("sess-1")
    );
    assert_eq!(
        parse_metadata(br#"{"session_id":"","rootConversationId":"root-1"}"#)
            .session
            .as_deref(),
        Some("root-1")
    );
    assert_eq!(
        parse_metadata(br#"{"session_id":"","rootConversationId":"","conversationId":"conv-1"}"#)
            .session
            .as_deref(),
        Some("conv-1")
    );
}
