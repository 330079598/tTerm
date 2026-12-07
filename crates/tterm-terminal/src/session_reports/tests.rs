use super::{SessionReport, SessionReportScanner};

fn scan(input: &[u8]) -> Vec<SessionReport> {
    let mut scanner = SessionReportScanner::new();
    scanner.scan(input)
}

fn scan_in_pieces(input: &[u8], pieces: &[usize]) -> Vec<SessionReport> {
    let mut scanner = SessionReportScanner::new();
    let mut reports = Vec::new();
    let mut start = 0;
    for end in pieces.iter().copied().chain(std::iter::once(input.len())) {
        reports.extend(scanner.scan(&input[start..end]));
        start = end;
    }
    reports
}

#[test]
fn complete_reports_are_returned_in_output_order() {
    let input = concat!(
        "before",
        "\x1b]7;file:///work/one\x07",
        "\x1b]133;A\x07",
        "\x1b]777;tterm-agent;codex;processing;abc-123;broadcast;C%3A%5Cwork\x07",
    );
    assert_eq!(
        scan(input.as_bytes()),
        vec![
            SessionReport::Cwd("/work/one".to_string()),
            SessionReport::Prompt,
            SessionReport::AgentReport(
                "tterm-agent;codex;processing;abc-123;broadcast;C%3A%5Cwork".to_string()
            ),
        ]
    );
}

#[test]
fn a_report_split_at_every_byte_is_still_one_report() {
    let input = b"\x1b]777;tterm-agent;claude;done;sess-1\x1b\\";
    for split in 1..input.len() {
        assert_eq!(
            scan_in_pieces(input, &[split]),
            vec![SessionReport::AgentReport(
                "tterm-agent;claude;done;sess-1".to_string()
            )],
            "split at {split}"
        );
    }
}

#[test]
fn prompt_and_output_marks_are_recognized_and_done_marks_report_their_status() {
    assert_eq!(scan(b"\x1b]133;A\x07"), vec![SessionReport::Prompt]);
    assert_eq!(scan(b"\x1b]633;A;aid=1\x1b\\"), vec![SessionReport::Prompt]);
    assert_eq!(scan(b"\x1b]133;C\x07"), vec![SessionReport::CommandStarted]);
    assert_eq!(
        scan(b"\x1b]133;D;1\x07"),
        vec![SessionReport::CommandDone { exit_code: Some(1) }]
    );
    assert_eq!(
        scan(b"\x1b]633;D;0\x1b\\"),
        vec![SessionReport::CommandDone { exit_code: Some(0) }]
    );
    assert_eq!(
        scan(b"\x1b]133;D\x07"),
        vec![SessionReport::CommandDone { exit_code: None }]
    );
    assert_eq!(
        scan(b"\x1b]133;D;notanumber\x07"),
        vec![SessionReport::CommandDone { exit_code: None }]
    );
}

#[test]
fn cwd_reports_keep_both_shell_integration_formats() {
    assert_eq!(
        scan(b"\x1b]7;file://host/work%20dir\x07"),
        Vec::<SessionReport>::new()
    );
    assert_eq!(
        scan(b"\x1b]7;file:///work%20dir\x07"),
        vec![SessionReport::Cwd("/work dir".to_string())]
    );
    assert_eq!(
        scan(b"\x1b]9;9;\"C:\\work dir\"\x07"),
        vec![SessionReport::Cwd("C:\\work dir".to_string())]
    );
}

#[test]
fn osc9_reports_a_notification_unless_it_is_the_conemu_working_directory() {
    assert_eq!(
        scan(b"\x1b]9;Build done\x07"),
        vec![SessionReport::OscNotification {
            code: 9,
            data: "Build done".to_string(),
        }]
    );
    assert_eq!(
        scan(b"\x1b]9;9;\"/work\"\x1b\\"),
        vec![SessionReport::Cwd("/work".to_string())]
    );
    // A `9;` payload that is not a directory is not a message either.
    assert!(scan(b"\x1b]9;9;\x07").is_empty());
}

#[test]
fn osc777_reports_notifications_and_agents_and_ignores_other_programs() {
    assert_eq!(
        scan(b"\x1b]777;notify;Title;Body with; semicolons\x07"),
        vec![SessionReport::OscNotification {
            code: 777,
            data: "notify;Title;Body with; semicolons".to_string(),
        }]
    );
    assert_eq!(
        scan(b"\x1b]777;tterm-agent;codex;done\x07"),
        vec![SessionReport::AgentReport(
            "tterm-agent;codex;done".to_string()
        )]
    );
    assert!(scan(b"\x1b]777;tterm-os;opened\x07").is_empty());
    assert!(scan(b"\x1b]777;other;title\x07").is_empty());
}

#[test]
fn osc777_os_reports_the_local_wsl_distribution() {
    assert_eq!(
        scan(b"\x1b]777;tterm-os;ubuntu;debian;Ubuntu\x07"),
        vec![SessionReport::OsReport(
            "tterm-os;ubuntu;debian;Ubuntu".to_string()
        )]
    );
    // An empty `ID_LIKE` is a valid report, not a missing field.
    assert_eq!(
        scan(b"\x1b]777;tterm-os;kali;;Kali GNU/Linux\x1b\\"),
        vec![SessionReport::OsReport(
            "tterm-os;kali;;Kali GNU/Linux".to_string()
        )]
    );
    // A report split across two writes is still one report.
    assert_eq!(
        scan_in_pieces(b"\x1b]777;tterm-os;arch;;Arch Linux\x07", &[14]),
        vec![SessionReport::OsReport(
            "tterm-os;arch;;Arch Linux".to_string()
        )]
    );
}

#[test]
fn malformed_os_reports_are_ignored() {
    // Two segments carry no distribution, and five carry one field too many.
    assert!(scan(b"\x1b]777;tterm-os;opened\x07").is_empty());
    assert!(scan(b"\x1b]777;tterm-os\x07").is_empty());
    assert!(scan(b"\x1b]777;tterm-os;a;b;c;d\x07").is_empty());
}

#[test]
fn osc99_passes_each_kitty_chunk_through_whole() {
    assert_eq!(
        scan(b"\x1b]99;i=build:d=0;p=title;Building\x07"),
        vec![SessionReport::OscNotification {
            code: 99,
            data: "i=build:d=0;p=title;Building".to_string(),
        }]
    );
    assert_eq!(
        scan(b"\x1b]99;i=build:p=body;done\x1b\\"),
        vec![SessionReport::OscNotification {
            code: 99,
            data: "i=build:p=body;done".to_string(),
        }]
    );
    // A chunk split across two writes is still one payload.
    assert_eq!(
        scan_in_pieces(b"\x1b]99;i=build:e=1;QnVpbHQ=\x07", &[12]),
        vec![SessionReport::OscNotification {
            code: 99,
            data: "i=build:e=1;QnVpbHQ=".to_string(),
        }]
    );
}

#[test]
fn osc633_e_reports_the_unescaped_command_line() {
    assert_eq!(
        scan(b"\x1b]633;E;docker ps\x07"),
        vec![SessionReport::CommandLine("docker ps".to_string())]
    );
    assert_eq!(
        scan(b"\x1b]633;E;dir C:\\x5ctmp\\x0a\\x09ls \\\\x\x07"),
        vec![SessionReport::CommandLine(
            "dir C:\\tmp\n\tls \\x".to_string()
        )]
    );
    // A C mark that carries a command is still only the start of one.
    assert_eq!(
        scan(b"\x1b]633;C;docker ps\x07"),
        vec![SessionReport::CommandStarted]
    );
    assert!(scan(b"\x1b]633;E;   \x07").is_empty());
}

#[test]
fn other_777_payloads_and_malformed_reports_are_ignored() {
    assert!(scan(b"\x1b]777;\x07").is_empty());
    assert!(scan(b"\x1b]777;tterm-agent;\xff\x07").is_empty());
    assert!(scan(b"\x1b]9999;future\x07").is_empty());
}

#[test]
fn an_overlong_payload_is_dropped_whole() {
    let mut input = b"\x1b]777;tterm-agent;codex;done;sess-1;direct;".to_vec();
    input.extend(std::iter::repeat_n(b'a', 33 * 1024));
    input.push(0x07);
    assert!(scan(&input).is_empty());
}

#[test]
fn command_mark_boundaries_match_the_production_report_scanner() {
    use super::SessionReportScanner;
    use crate::command_mark::CommandMark;

    let input = concat!(
        "before",
        "\x1b]133;A\x07",
        "\x1b]0;a title with 133;A inside\x07",
        "\x1bPdcs with ]133;A inside\x07\x1b\\",
        "\x1b]133;C\x1b\\",
        "\x1b]8;;https://example.com/133;A\x07",
        "\x1b]133;D;7\x07",
        "\x1b]133;A\x1bX",
        "\x1b]633;D;0\x07",
    )
    .as_bytes();

    for split in 0..=input.len() {
        let chunks = [&input[..split], &input[split..]];
        let mut reports = SessionReportScanner::new();
        let mut commands = SessionReportScanner::for_command_marks();
        let mut report_marks = Vec::<(usize, CommandMark)>::new();
        let mut command_marks = Vec::<(usize, CommandMark)>::new();
        let mut offset = 0;
        for chunk in chunks {
            report_marks.extend(
                reports
                    .scan_controls(chunk)
                    .into_iter()
                    .filter_map(|control| control.mark.map(|mark| (offset + control.end, mark))),
            );
            command_marks.extend(
                commands
                    .scan_command_marks(chunk)
                    .into_iter()
                    .map(|event| (offset + event.end, event.mark)),
            );
            offset += chunk.len();
        }
        assert_eq!(
            command_marks, report_marks,
            "both scanners must agree at split {split}"
        );
    }
}
