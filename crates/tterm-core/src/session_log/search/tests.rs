use super::*;
use crate::session_log::library;
use flate2::Compression;
use flate2::write::GzEncoder;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("tterm-log-search-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }

    fn write_gz(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        let mut encoder = GzEncoder::new(File::create(&path).unwrap(), Compression::default());
        encoder.write_all(content.as_bytes()).unwrap();
        encoder.finish().unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn head(profile: &str, started_at_ms: u64) -> String {
    format!(
        "# tTerm session log\n# type=ssh profile={profile} host=10.0.0.8 port=22 username=root startedAt={started_at_ms} tab=t\n"
    )
}

fn request(query: &str) -> SessionLogSearchRequest {
    SessionLogSearchRequest {
        query: query.to_string(),
        case_sensitive: false,
        session_id: None,
        max_matches: DEFAULT_MAX_MATCHES,
        context_lines: DEFAULT_CONTEXT_LINES,
    }
}

fn never_cancelled() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn missing_and_empty_directories_return_empty_results() {
    let missing =
        std::env::temp_dir().join(format!("tterm-log-search-missing-{}", uuid::Uuid::new_v4()));
    let empty = TempDir::new();
    for root in [missing.as_path(), empty.0.as_path()] {
        let outcome =
            search_session_logs_in(root, &request("needle"), |_| true, &never_cancelled()).unwrap();
        assert!(outcome.matches.is_empty());
        assert_eq!(outcome.searched_sessions, 0);
        assert!(!outcome.truncated);
    }
}

#[test]
fn rejects_empty_or_whitespace_queries() {
    let dir = TempDir::new();
    for query in ["", "   ", "\t\n"] {
        let error = search_session_logs_in(&dir.0, &request(query), |_| true, &never_cancelled())
            .unwrap_err();
        assert_eq!(error, "Search query cannot be empty");
    }
}

#[test]
fn matches_case_sensitively_and_insensitively() {
    let dir = TempDir::new();
    let mut content = head("prod", 1_000);
    content.push_str("Hello World\nhello world\n");
    dir.write("s.log", &content);

    let mut case_sensitive = request("Hello");
    case_sensitive.case_sensitive = true;
    let outcome =
        search_session_logs_in(&dir.0, &case_sensitive, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].line_number, 1);

    let insensitive = request("HELLO");
    let outcome =
        search_session_logs_in(&dir.0, &insensitive, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 2);
    assert_eq!(outcome.matches[0].line, "Hello World");
    assert_eq!(outcome.matches[1].line, "hello world");
}

#[test]
fn keeps_meaningful_spaces_in_the_query() {
    let dir = TempDir::new();
    let mut content = head("prod", 1_000);
    content.push_str("alpha beta\nalphabeta\n");
    dir.write("s.log", &content);

    let outcome =
        search_session_logs_in(&dir.0, &request("alpha beta"), |_| true, &never_cancelled())
            .unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].line_number, 1);
}

#[test]
fn returns_context_lines_around_matches() {
    let dir = TempDir::new();
    let mut content = head("prod api", 1_700_000_000_000);
    content.push_str("alpha\nbravo\ncharlie\ndelta\necho\nfoxtrot\n");
    dir.write("s.log", &content);

    let mut request = request("charlie");
    request.context_lines = 2;
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 1);
    let found = &outcome.matches[0];
    assert_eq!(found.session_id, "s");
    assert_eq!(found.session_type, "ssh");
    assert_eq!(found.profile, "prod api");
    assert_eq!(found.host, "10.0.0.8");
    assert_eq!(found.port, Some(22));
    assert_eq!(found.username.as_deref(), Some("root"));
    assert_eq!(found.started_at_ms, 1_700_000_000_000);
    assert_eq!(found.line_number, 3);
    assert_eq!(found.line, "charlie");
    assert_eq!(found.before, ["alpha", "bravo"]);
    assert_eq!(found.after, ["delta", "echo"]);
    assert_eq!(outcome.searched_sessions, 1);
    assert!(!outcome.truncated);
}

#[test]
fn skips_metadata_header_lines() {
    let dir = TempDir::new();
    let content = format!("{}terminal output\n", head("alpha", 1_000));
    dir.write("s.log", &content);

    for query in ["tTerm session log", "type=ssh", "profile=alpha", "terminal"] {
        let outcome =
            search_session_logs_in(&dir.0, &request(query), |_| true, &never_cancelled()).unwrap();
        if query == "terminal" {
            assert_eq!(outcome.matches.len(), 1);
            assert_eq!(outcome.matches[0].line_number, 1);
        } else {
            assert!(outcome.matches.is_empty(), "metadata matched {query}");
        }
    }
}

#[test]
fn allow_session_hides_unauthorized_sessions() {
    let dir = TempDir::new();
    dir.write(
        "visible.log",
        &format!("{}needle here\n", head("prod", 1_000)),
    );
    dir.write(
        "hidden.log",
        &format!("{}needle secret\n", head("prod", 2_000)),
    );

    let outcome = search_session_logs_in(
        &dir.0,
        &request("needle"),
        |session| session.id == "visible",
        &never_cancelled(),
    )
    .unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].session_id, "visible");
    assert_eq!(outcome.searched_sessions, 1);
    assert!(!outcome.truncated);
}

#[test]
fn reads_gzip_and_multipart_logs_in_order() {
    let dir = TempDir::new();
    dir.write(
        "s.log",
        &format!("{}alpha match\nbeta\n", head("prod", 1_000)),
    );
    dir.write_gz(
        "s.001.log.gz",
        &format!("{}gamma match\ndelta\n", head("prod", 1_000)),
    );
    dir.write(
        "s.002.log",
        &format!("{}epsilon match\n", head("prod", 1_000)),
    );

    let outcome =
        search_session_logs_in(&dir.0, &request("match"), |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 3);
    let lines: Vec<usize> = outcome.matches.iter().map(|m| m.line_number).collect();
    assert_eq!(lines, [1, 3, 5]);
    assert_eq!(outcome.matches[0].before, Vec::<String>::new());
    assert_eq!(outcome.matches[0].after, ["beta"]);
    assert_eq!(outcome.matches[1].before, ["beta"]);
    assert_eq!(outcome.matches[1].after, ["delta"]);
    assert_eq!(outcome.matches[2].before, ["delta"]);
    assert!(outcome.matches[2].after.is_empty());
}

#[test]
fn max_matches_truncates_and_fills_the_last_context() {
    let dir = TempDir::new();
    let mut content = head("prod", 1_000);
    content.push_str("match one\nmatch two\nmatch three\nmatch four\n");
    dir.write("s.log", &content);

    let mut request = request("match");
    request.max_matches = 2;
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 2);
    assert_eq!(outcome.matches[0].line_number, 1);
    assert_eq!(outcome.matches[0].after, ["match two"]);
    assert_eq!(outcome.matches[1].line_number, 2);
    assert_eq!(outcome.matches[1].after, ["match three"]);
    assert!(outcome.truncated);
}

#[test]
fn max_matches_at_the_end_is_not_truncated() {
    let dir = TempDir::new();
    let content = format!("{}match one\nmatch two\n", head("prod", 1_000));
    dir.write("s.log", &content);

    let mut request = request("match");
    request.max_matches = 2;
    request.context_lines = 0;
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 2);
    assert!(!outcome.truncated);
}

#[test]
fn clamps_match_and_context_limits() {
    let dir = TempDir::new();
    let mut content = head("prod", 1_000);
    for index in 0..6 {
        content.push_str(&format!("match {index}\n"));
    }
    dir.write("s.log", &content);

    let mut request = request("match");
    request.max_matches = 0;
    request.context_lines = MAX_CONTEXT_LINES + 10;
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert!(outcome.truncated);
    assert!(outcome.matches[0].before.len() <= MAX_CONTEXT_LINES);
    assert!(outcome.matches[0].after.len() <= MAX_CONTEXT_LINES);
}

#[test]
fn filters_by_exact_session_id() {
    let dir = TempDir::new();
    dir.write("first.log", &format!("{}needle\n", head("prod", 1_000)));
    dir.write("second.log", &format!("{}needle\n", head("prod", 2_000)));

    let mut request = request("needle");
    request.session_id = Some("second".to_string());
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].session_id, "second");
    assert_eq!(outcome.searched_sessions, 1);

    request.session_id = Some("second-extra".to_string());
    let outcome = search_session_logs_in(&dir.0, &request, |_| true, &never_cancelled()).unwrap();
    assert!(outcome.matches.is_empty());
    assert_eq!(outcome.searched_sessions, 0);
}

#[test]
fn cancelled_search_stops_immediately() {
    let dir = TempDir::new();
    dir.write("s.log", &format!("{}needle\n", head("prod", 1_000)));
    let cancelled = AtomicBool::new(true);
    let error =
        search_session_logs_in(&dir.0, &request("needle"), |_| true, &cancelled).unwrap_err();
    assert_eq!(error, "The session log search was cancelled.");
}

#[test]
fn searches_nested_sessions_and_skips_sessions_without_plain_logs() {
    let dir = TempDir::new();
    fs::create_dir_all(dir.0.join("2026")).unwrap();
    dir.write(
        "2026/nested.log",
        &format!("{}nested needle\n", head("nested", 1_000)),
    );
    let raw_header = r#"{"metadata":{"host":"10.0.0.8","port":22,"profile":"raw","sessionNonce":1,"sessionType":"ssh","startedAtMs":1000,"tabId":"t","username":"root"},"type":"header","version":1}"#;
    dir.write("raw.tlog", &format!("{raw_header}\n"));

    let outcome =
        search_session_logs_in(&dir.0, &request("needle"), |_| true, &never_cancelled()).unwrap();
    assert_eq!(outcome.matches.len(), 1);
    assert_eq!(outcome.matches[0].session_id, "2026/nested");
    assert_eq!(outcome.searched_sessions, 1);
    assert!(!outcome.truncated);
    let sessions = library::list_sessions_in(&dir.0).unwrap();
    assert_eq!(sessions.len(), 2);
}
