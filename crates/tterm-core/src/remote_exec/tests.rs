use super::connect::{VAULT_LOCKED_ERROR, enforce_host_key_policy};
use super::job_stream::StreamWindow;
use super::jobs::{
    JobStatus, MAX_RETAINED_JOB_OUTPUT_BYTES, decode_job_cursor, encode_job_cursor, no_job_message,
};
use super::pool::ConnectionKey;
use super::pool::ConnectionPool;
use super::pool::idle_connection_reapable;
use super::run::{
    compose_command, effective_max_output_bytes, effective_timeout_secs, encode_stdin,
    prepare_request,
};
use super::sudo::{redact_sudo_outcome, resolve_mcp_sudo_password, wrap_sudo_command};
use super::truncate::{OutputBuffer, StreamDecoder};
use super::{
    DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_TIMEOUT_SECS, ExecOutcome, ExecRequest, MAX_MAX_OUTPUT_BYTES,
    MAX_STDIN_BYTES, MAX_TIMEOUT_SECS, MIN_MAX_OUTPUT_BYTES,
};
use crate::core::session::normalize_connection;
use crate::core::session::types::{PtyConnectionOptions, SessionPlan, sudo_secret_key};
#[cfg(unix)]
use crate::events::{AppEvent, EventSink};
#[cfg(unix)]
use crate::prompts::PromptBroker;
#[cfg(unix)]
use crate::session_log::{LogContext, SessionLogState};
#[cfg(unix)]
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::crypto::SecretKey;
use crate::ssh::secret_store::store;
use crate::ssh::secret_store::types::SecretStoreState;
#[cfg(unix)]
use crate::ssh::test_sshd::{TempDir, TestSshd, current_user};
use crate::ssh::types::HostKeyVerificationMode;
use crate::terminal::encoding::TerminalEncoding;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(unix)]
use std::sync::{Arc, OnceLock};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;
#[cfg(unix)]
use tokio::sync::watch;
#[cfg(unix)]
use tterm_platform::window::MainWindow;

#[test]
fn command_composition_quotes_cwd_and_skips_blank_directories() {
    assert_eq!(compose_command("ls -la", None), "ls -la");
    assert_eq!(compose_command("ls", Some("")), "ls");
    assert_eq!(compose_command("ls", Some("   ")), "ls");
    assert_eq!(
        compose_command("ls", Some("/tmp/a b")),
        "cd '/tmp/a b' && ls"
    );
    assert_eq!(compose_command("ls", Some("-rf")), "cd './-rf' && ls");
    assert_eq!(
        compose_command("echo 'x'", Some("it's")),
        "cd 'it'\\''s' && echo 'x'"
    );
}

#[test]
fn output_under_the_limit_is_kept_verbatim() {
    let mut buffer = OutputBuffer::new(100);
    buffer.push_str("hello ");
    buffer.push_str("world");
    let output = buffer.finish();
    assert!(!output.truncated);
    assert_eq!(output.text, "hello world");
}

#[test]
fn output_over_the_limit_keeps_head_and_tail_with_one_marker() {
    let mut buffer = OutputBuffer::new(80);
    buffer.push_str("HEAD");
    buffer.push_str(&"x".repeat(500));
    buffer.push_str("TAIL");
    let output = buffer.finish();
    assert!(output.truncated);
    assert!(output.text.starts_with("HEAD"), "{}", output.text);
    assert!(output.text.ends_with("TAIL"), "{}", output.text);
    assert_eq!(
        output.text.matches("[truncated").count(),
        1,
        "{}",
        output.text
    );
    assert!(output.text.contains("bytes]"), "{}", output.text);
    assert!(output.text.len() <= 80, "len={}", output.text.len());
}

#[test]
fn truncation_does_not_split_multibyte_characters() {
    let mut buffer = OutputBuffer::new(100);
    let text = "中".repeat(200);
    // Each character is three bytes, so six-byte chunks stay valid UTF-8.
    for chunk in text.as_bytes().chunks(6) {
        let part = std::str::from_utf8(chunk).unwrap();
        buffer.push_str(part);
    }
    let output = buffer.finish();
    assert!(output.truncated);
    assert!(output.text.starts_with('中'), "{}", output.text);
    assert!(output.text.ends_with('中'), "{}", output.text);
    assert!(output.text.len() <= 100, "len={}", output.text.len());
}

#[test]
fn stream_decoder_handles_split_utf8_and_invalid_bytes() {
    let mut decoder = StreamDecoder::new(TerminalEncoding::default());
    let bytes = "中".as_bytes();
    let first = decoder.decode(&bytes[..1]);
    let second = decoder.decode(&bytes[1..]);
    assert_eq!(format!("{first}{second}"), "中");
    assert!(decoder.decode(&[0xff]).contains('\u{fffd}'));
    let _ = decoder.finish();
}

#[test]
fn stream_decoder_uses_the_profile_encoding() {
    let encoding = TerminalEncoding::from_label(Some("gbk"));
    let mut decoder = StreamDecoder::new(encoding);
    let mut text = decoder.decode(&[0xd6]);
    text.push_str(&decoder.decode(&[0xd0, 0xce, 0xc4]));
    assert_eq!(text, "中文");
    assert_eq!(
        encode_stdin(Some("中"), encoding).unwrap(),
        vec![0xd6, 0xd0]
    );
}

#[test]
fn limits_use_defaults_and_clamp_to_the_supported_range() {
    assert_eq!(effective_timeout_secs(None), DEFAULT_TIMEOUT_SECS);
    assert_eq!(effective_timeout_secs(Some(1)), 1);
    assert_eq!(effective_timeout_secs(Some(0)), 1);
    assert_eq!(
        effective_timeout_secs(Some(MAX_TIMEOUT_SECS + 100)),
        MAX_TIMEOUT_SECS
    );
    assert_eq!(
        effective_max_output_bytes(None, None),
        DEFAULT_MAX_OUTPUT_BYTES
    );
    assert_eq!(
        effective_max_output_bytes(Some(1), None),
        MIN_MAX_OUTPUT_BYTES
    );
    assert_eq!(
        effective_max_output_bytes(Some(MAX_MAX_OUTPUT_BYTES + 1), None),
        MAX_MAX_OUTPUT_BYTES
    );
    assert_eq!(effective_max_output_bytes(None, Some(2048)), 2048);
    assert_eq!(
        effective_max_output_bytes(Some(MAX_MAX_OUTPUT_BYTES), Some(2048)),
        2048
    );
    assert_eq!(effective_max_output_bytes(Some(1024), Some(2048)), 1024);
    assert_eq!(
        effective_max_output_bytes(None, Some(1)),
        MIN_MAX_OUTPUT_BYTES
    );
    assert_eq!(
        effective_max_output_bytes(None, Some(u64::MAX)),
        DEFAULT_MAX_OUTPUT_BYTES
    );
    assert_eq!(
        effective_max_output_bytes(Some(usize::MAX), Some(u64::MAX)),
        MAX_MAX_OUTPUT_BYTES
    );
}

#[test]
fn pooled_connections_are_reaped_only_when_idle_and_expired() {
    let timeout = Duration::from_secs(300);
    assert!(!idle_connection_reapable(
        1,
        true,
        timeout + Duration::from_secs(60),
        timeout
    ));
    assert!(!idle_connection_reapable(
        0,
        true,
        Duration::from_secs(299),
        timeout
    ));
    assert!(!idle_connection_reapable(0, false, timeout, timeout));
    assert!(idle_connection_reapable(0, true, timeout, timeout));
    assert!(idle_connection_reapable(
        0,
        true,
        timeout + Duration::from_secs(1),
        timeout
    ));
    let pool = ConnectionPool::default();
    assert_eq!(pool.reap_idle(Duration::ZERO), 0);
}

#[test]
fn stdin_is_limited_to_sixty_four_kibibytes() {
    let exact = "a".repeat(MAX_STDIN_BYTES);
    assert_eq!(
        encode_stdin(Some(&exact), TerminalEncoding::default())
            .unwrap()
            .len(),
        MAX_STDIN_BYTES
    );
    let too_large = "a".repeat(MAX_STDIN_BYTES + 1);
    let error = encode_stdin(Some(&too_large), TerminalEncoding::default()).unwrap_err();
    assert!(error.contains("64 KiB"), "{error}");
}

#[test]
fn host_key_policy_is_always_pinned_for_mcp() {
    for mode in [
        HostKeyVerificationMode::PromptAndPersist,
        HostKeyVerificationMode::TrustUnknownForSession,
        HostKeyVerificationMode::RequirePinnedHostKey,
    ] {
        assert_eq!(
            enforce_host_key_policy(mode),
            HostKeyVerificationMode::RequirePinnedHostKey
        );
    }
}

#[test]
fn locked_vault_message_asks_the_user_to_unlock_tterm() {
    assert_eq!(
        VAULT_LOCKED_ERROR,
        "tTerm is locked; unlock it in the application first"
    );
}

fn sample_plan(password: &str, host: &str) -> SessionPlan {
    normalize_connection(Some(PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        profile_id: Some("p1".to_string()),
        profile_name: Some("prod".to_string()),
        host: Some(host.to_string()),
        port: Some(22),
        username: Some("deploy".to_string()),
        auth_method: Some("password".to_string()),
        password: Some(password.to_string()),
        ..PtyConnectionOptions::default()
    }))
    .expect("ssh plan")
}

#[test]
fn connection_key_matches_the_plan_and_tracks_credentials() {
    let first = sample_plan("secret", "10.0.0.1");
    let same = sample_plan("secret", "10.0.0.1");
    let other_password = sample_plan("other", "10.0.0.1");
    let other_host = sample_plan("secret", "10.0.0.2");
    assert_eq!(
        ConnectionKey::for_plan(&first),
        ConnectionKey::for_plan(&same)
    );
    assert_ne!(
        ConnectionKey::for_plan(&first),
        ConnectionKey::for_plan(&other_password)
    );
    assert_ne!(
        ConnectionKey::for_plan(&first),
        ConnectionKey::for_plan(&other_host)
    );
}

#[cfg(unix)]
struct NoopSink;

#[cfg(unix)]
impl EventSink for NoopSink {
    fn emit(&self, _: AppEvent) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(unix)]
struct NoopWindow;

#[cfg(unix)]
impl MainWindow for NoopWindow {
    fn save_before_update(&self) -> tterm_platform::PlatformFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn send_to_background(&self, _: bool) -> Result<(), String> {
        Ok(())
    }

    fn show_and_focus(&self) -> Result<(), String> {
        Ok(())
    }

    fn reveal_for_prompt(&self) -> Result<(), String> {
        Ok(())
    }

    fn set_attention(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(unix)]
fn test_connection_context() -> ConnectionContext {
    let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
    ConnectionContext {
        events: sink.clone(),
        prompts: Arc::new(PromptBroker::new(sink.clone())),
        window: Arc::new(NoopWindow),
        ptys: std::sync::Weak::new(),
        log: LogContext {
            state: Arc::new(SessionLogState::default()),
            events: sink,
        },
    }
}

/// Initializes the same isolated storage the shared test fixtures use, without
/// holding a separate tokio runtime inside an async test.
#[cfg(unix)]
fn ensure_test_storage() {
    static STORAGE: OnceLock<Result<(), String>> = OnceLock::new();
    STORAGE
        .get_or_init(|| {
            let root =
                std::env::temp_dir().join(format!("tterm-app-services-{}", std::process::id()));
            let paths = crate::paths::AppPaths {
                config_dir: root.join("config"),
                data_dir: root.join("data"),
                local_data_dir: root.join("local-data"),
                cache_dir: root.join("cache"),
                log_dir: root.join("logs"),
                download_dir: None,
                temp_dir: root.join("temp"),
            };
            crate::config::paths::init_config_dir(&paths)?;
            crate::db::init().map(|_| ())
        })
        .as_ref()
        .expect("initialize isolated test storage");
}

#[cfg(unix)]
fn real_sshd_plan(sshd: &TestSshd) -> SessionPlan {
    ensure_test_storage();
    normalize_connection(Some(PtyConnectionOptions {
        connection_type: Some("ssh".to_string()),
        profile_id: Some("remote-exec-test".to_string()),
        profile_name: Some("remote-exec-test".to_string()),
        host: Some("127.0.0.1".to_string()),
        port: Some(sshd.port),
        username: Some(current_user()),
        auth_method: Some("key".to_string()),
        private_key_path: Some(sshd.client_key.to_string_lossy().into_owned()),
        agent_forward: false,
        sftp_sudo: false,
        ..PtyConnectionOptions::default()
    }))
    .expect("ssh plan")
}

#[cfg(unix)]
fn request(command: &str) -> ExecRequest {
    ExecRequest {
        host_id: "unused".to_string(),
        command: command.to_string(),
        ..ExecRequest::default()
    }
}

#[cfg(unix)]
async fn run_real(
    sshd: &TestSshd,
    request: ExecRequest,
    mode: HostKeyVerificationMode,
) -> Result<super::ExecOutcome, String> {
    let connection = test_connection_context();
    let pool = ConnectionPool::default();
    let plan = real_sshd_plan(sshd);
    let (_sender, cancel) = watch::channel(false);
    let cooldown = super::guard::AuthCooldownTracker::default();
    let deps = super::run::RunDeps {
        connection: &connection,
        pool: &pool,
        auth_cooldown: &cooldown,
        host_key_mode: mode,
    };
    super::run::run_on_plan_with_key_mode(deps, &plan, request, None, cancel).await
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "spawns a real sshd; run with --ignored real_sshd"]
async fn real_sshd_reports_exit_status_stderr_cwd_and_stdin() {
    let sshd = TestSshd::spawn(12430, &["-t", "ed25519"], "").await;
    let dir = TempDir::new();
    let mut request = request("cat; printf 'err\\n' >&2; pwd; exit 7");
    request.cwd = Some(dir.path.to_string_lossy().into_owned());
    request.stdin = Some("hello stdin\n".to_string());

    let outcome = run_real(
        &sshd,
        request,
        HostKeyVerificationMode::TrustUnknownForSession,
    )
    .await
    .expect("run command");
    assert!(!outcome.timed_out);
    assert_eq!(outcome.exit_status, Some(7), "stderr: {}", outcome.stderr);
    assert_eq!(outcome.stderr, "err\n");
    assert!(
        outcome.stdout.contains("hello stdin\n"),
        "{}",
        outcome.stdout
    );
    let dir_name = dir.path.file_name().unwrap().to_string_lossy();
    assert!(outcome.stdout.contains(&*dir_name), "{}", outcome.stdout);
    assert!(!outcome.stdout_truncated);
    assert!(!outcome.stderr_truncated);
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "spawns a real sshd; run with --ignored real_sshd"]
async fn real_sshd_truncates_large_stdout_and_stderr_independently() {
    let sshd = TestSshd::spawn(12431, &["-t", "ed25519"], "").await;
    let command = "i=0; while [ \"$i\" -lt 2000 ]; do \
        printf 'out-line-%04d\\n' \"$i\"; \
        printf 'err-line-%04d\\n' \"$i\" >&2; \
        i=$((i + 1)); done";
    let mut request = request(command);
    request.max_output_bytes = Some(MIN_MAX_OUTPUT_BYTES);

    let outcome = run_real(
        &sshd,
        request,
        HostKeyVerificationMode::TrustUnknownForSession,
    )
    .await
    .expect("run command");
    assert_eq!(outcome.exit_status, Some(0));
    assert!(outcome.stdout_truncated);
    assert!(outcome.stderr_truncated);
    assert!(
        outcome.stdout.starts_with("out-line-0000\n"),
        "{}",
        outcome.stdout
    );
    assert!(
        outcome.stdout.contains("out-line-1999\n"),
        "{}",
        outcome.stdout
    );
    assert!(
        outcome.stderr.starts_with("err-line-0000\n"),
        "{}",
        outcome.stderr
    );
    assert!(
        outcome.stderr.contains("err-line-1999\n"),
        "{}",
        outcome.stderr
    );
    assert_eq!(outcome.stdout.matches("[truncated").count(), 1);
    assert_eq!(outcome.stderr.matches("[truncated").count(), 1);
    assert!(outcome.stdout.len() <= MIN_MAX_OUTPUT_BYTES);
    assert!(outcome.stderr.len() <= MIN_MAX_OUTPUT_BYTES);
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "spawns a real sshd; run with --ignored real_sshd"]
async fn real_sshd_timeout_closes_the_channel() {
    let sshd = TestSshd::spawn(12432, &["-t", "ed25519"], "").await;
    let mut request = request("printf 'started\\n'; sleep 30; echo finished");
    request.timeout_secs = Some(1);

    let started = Instant::now();
    let outcome = run_real(
        &sshd,
        request,
        HostKeyVerificationMode::TrustUnknownForSession,
    )
    .await
    .expect("timeout is an outcome");
    assert!(outcome.timed_out);
    assert_eq!(outcome.exit_status, None);
    assert!(!outcome.stdout.contains("finished"), "{}", outcome.stdout);
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "timeout took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "spawns a real sshd; run with --ignored real_sshd"]
async fn real_sshd_cancellation_stops_the_command() {
    let sshd = TestSshd::spawn(12433, &["-t", "ed25519"], "").await;
    let connection = test_connection_context();
    let pool = ConnectionPool::default();
    let plan = real_sshd_plan(&sshd);
    let (sender, cancel) = watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = sender.send(true);
    });
    let mut request = request("sleep 30");
    request.timeout_secs = Some(30);

    let started = Instant::now();
    let cooldown = super::guard::AuthCooldownTracker::default();
    let deps = super::run::RunDeps {
        connection: &connection,
        pool: &pool,
        auth_cooldown: &cooldown,
        host_key_mode: HostKeyVerificationMode::TrustUnknownForSession,
    };
    let result = super::run::run_on_plan_with_key_mode(deps, &plan, request, None, cancel).await;
    assert!(result.is_err());
    assert!(
        result.unwrap_err().contains("cancelled"),
        "cancellation should explain itself"
    );
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "cancel took {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "spawns a real sshd; run with --ignored real_sshd"]
async fn real_sshd_unknown_host_key_is_rejected_without_waiting_for_a_prompt() {
    let sshd = TestSshd::spawn(12434, &["-t", "ed25519"], "").await;
    let connection = test_connection_context();
    let pool = ConnectionPool::default();
    let plan = real_sshd_plan(&sshd);
    let (_sender, cancel) = watch::channel(false);
    let cooldown = super::guard::AuthCooldownTracker::default();

    let result = tokio::time::timeout(
        Duration::from_secs(10),
        super::run::run_on_plan(
            &connection,
            &pool,
            &cooldown,
            &plan,
            request("true"),
            None,
            cancel,
        ),
    )
    .await
    .expect("host key rejection must not wait for a prompt");
    let error = result.expect_err("unpinned host key must fail");
    assert!(
        error.contains("Connect once in tTerm"),
        "unexpected error: {error}"
    );
}

#[test]
fn job_cursors_are_opaque_and_reject_malformed_tokens() {
    let cursor = encode_job_cursor("job-1", 12, 34);
    let decoded = decode_job_cursor(&cursor).expect("decode cursor");
    assert_eq!(decoded.job_id, "job-1");
    assert_eq!(decoded.stdout_offset, 12);
    assert_eq!(decoded.stderr_offset, 34);
    assert!(decode_job_cursor("not a cursor").is_err());
    assert!(decode_job_cursor("").is_err());
    assert_eq!(
        no_job_message("missing"),
        "No available job is named \"missing\"."
    );
    assert_eq!(JobStatus::Running.as_str(), "running");
    assert_eq!(JobStatus::TimedOut.as_str(), "timed_out");
}

#[test]
fn stream_window_reads_new_output_and_preserves_utf8_boundaries() {
    let mut window = StreamWindow::new();
    window.append("hello ");
    let first = window.read(0, 1024).expect("first read");
    assert_eq!(first.text, "hello ");
    assert_eq!(first.next_offset, 6);
    assert!(!first.truncated);
    assert_eq!(first.dropped_bytes, 0);
    window.append("world");
    let second = window.read(first.next_offset, 1024).expect("second read");
    assert_eq!(second.text, "world");
    assert_eq!(second.next_offset, 11);

    let mut wide = StreamWindow::new();
    let text = "中".repeat(10);
    wide.append(&text);
    let chunk = wide.read(0, 4).expect("wide read");
    assert_eq!(chunk.text, "中");
    assert_eq!(chunk.next_offset, 3);
}

#[test]
fn stream_window_drops_oldest_bytes_and_reports_the_gap() {
    let mut window = StreamWindow::new();
    for _ in 0..(MAX_RETAINED_JOB_OUTPUT_BYTES / 1024 + 2) {
        window.append(&"x".repeat(1024));
    }
    assert!(window.start_offset() > 0);
    assert_eq!(
        window.end_offset() - window.start_offset(),
        MAX_RETAINED_JOB_OUTPUT_BYTES as u64
    );
    let read = window.read(0, 1024).expect("clamped read");
    assert!(read.truncated);
    assert_eq!(read.dropped_bytes, window.start_offset());
    assert_eq!(read.next_offset, window.start_offset() + 1024);

    let mut wide = StreamWindow::new();
    let wide_chunk = "中".repeat(MAX_RETAINED_JOB_OUTPUT_BYTES / 3 + 10);
    wide.append(&wide_chunk);
    let read = wide.read(0, 4).expect("wide gap read");
    assert!(read.truncated);
    assert!(wide.start_offset() > 0);
    assert_eq!(read.text, "中");
}

static SUDO_SECRET_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unique_sudo_profile(label: &str) -> (String, String) {
    let suffix = SUDO_SECRET_COUNTER.fetch_add(1, Ordering::Relaxed);
    let id = format!("mcp-sudo-{label}-{}-{suffix}", std::process::id());
    let name = format!("{id}-name");
    (id, name)
}

fn unlocked_secret_state() -> (SecretStoreState, SecretKey) {
    let _app = crate::services::test_support::app();
    let key = SecretKey::generate();
    let state = SecretStoreState::new();
    {
        let mut runtime = state.inner.lock().expect("secret state lock");
        runtime.data_key = Some(key.clone());
    }
    (state, key)
}

fn save_sudo_test_secret(key: &SecretKey, name: &str, password: &str) {
    crate::db::write(|transaction| store::put_secret(transaction, key, name, password))
        .expect("save test secret");
}

fn save_sudo_test_profile(id: &str, name: &str, sudo_autofill: bool) {
    let profile: crate::profiles::types::SavedProfile = serde_json::from_value(serde_json::json!({
        "id": id,
        "name": name,
        "connection_type": "ssh",
        "host": "example.com",
        "port": 22,
        "username": "root",
        "auth_method": "password",
        "sudo_autofill": sudo_autofill
    }))
    .expect("profile fixture");
    crate::db::write(|transaction| crate::profiles::storage::upsert_profile(transaction, &profile))
        .expect("save test profile");
}

#[test]
fn sudo_password_prefers_the_dedicated_secret_and_ignores_sudo_autofill() {
    let (state, key) = unlocked_secret_state();
    let (id, name) = unique_sudo_profile("prefer");
    save_sudo_test_profile(&id, &name, false);
    save_sudo_test_secret(&key, &sudo_secret_key(&id), "dedicated-sudo-secret");
    save_sudo_test_secret(&key, &id, "login-secret");

    let password = resolve_mcp_sudo_password(&state, &id, &name)
        .expect("resolve sudo password")
        .expect("sudo password should exist");
    assert_eq!(password.as_str(), "dedicated-sudo-secret");
}

#[test]
fn sudo_password_falls_back_to_login_secret_and_allows_missing_passwords() {
    let (state, key) = unlocked_secret_state();
    let (id, name) = unique_sudo_profile("fallback");
    save_sudo_test_profile(&id, &name, false);
    save_sudo_test_secret(&key, &id, "login-only-secret");
    let password = resolve_mcp_sudo_password(&state, &id, &name)
        .expect("resolve login password")
        .expect("login password should exist");
    assert_eq!(password.as_str(), "login-only-secret");

    let (name_id, fallback_name) = unique_sudo_profile("name-fallback");
    save_sudo_test_secret(&key, &fallback_name, "profile-name-secret");
    let name_password = resolve_mcp_sudo_password(&state, &name_id, &fallback_name)
        .expect("resolve profile name password")
        .expect("profile name password should exist");
    assert_eq!(name_password.as_str(), "profile-name-secret");

    let (missing_id, missing_name) = unique_sudo_profile("missing");
    assert_eq!(
        resolve_mcp_sudo_password(&state, &missing_id, &missing_name)
            .expect("missing passwords are allowed"),
        None
    );
}

#[test]
fn sudo_password_reports_a_locked_vault() {
    let state = SecretStoreState::new();
    let error = resolve_mcp_sudo_password(&state, "locked-host", "locked-host")
        .expect_err("locked vault must fail");
    assert_eq!(error, VAULT_LOCKED_ERROR);
}

#[test]
fn elevated_commands_reject_stdin_input() {
    let request = ExecRequest {
        host_id: "host".to_string(),
        command: "id".to_string(),
        sudo: true,
        stdin: Some("input".to_string()),
        ..ExecRequest::default()
    };
    let error = prepare_request(&request, TerminalEncoding::default(), None)
        .err()
        .expect("stdin must be rejected");
    assert_eq!(
        error,
        "Elevated sudo commands cannot also accept stdin input."
    );
}

#[test]
fn sudo_wrapper_and_redaction_are_wired_in_the_remote_exec_module() {
    let wrapped = wrap_sudo_command("id", true);
    assert!(wrapped.contains("sudo -S -p '' -v </dev/stdin"));
    assert!(wrapped.contains("sudo -n -- sh -c 'id' </dev/null"));
    let password = zeroize::Zeroizing::new("secret-password".to_string());
    let mut outcome = ExecOutcome {
        exit_status: Some(0),
        signal: None,
        timed_out: false,
        stdout: "before secret-password after".to_string(),
        stderr: "error secret-password".to_string(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 1,
    };
    redact_sudo_outcome(&mut outcome, Some(&password));
    assert_eq!(outcome.stdout, "before [redacted] after");
    assert_eq!(outcome.stderr, "error [redacted]");
}
