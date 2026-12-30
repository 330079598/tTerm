//! Prepares and runs one command on an SSH exec channel.

use russh::client::{Handle, Msg};
use russh::{Channel, ChannelMsg, Sig};
use std::time::Duration;
use tokio::sync::watch;
use zeroize::Zeroizing;

use crate::core::session::types::SessionPlan;
use crate::sftp::internal::exec::{cancelled, shell_path};
use crate::ssh::context::ConnectionContext;
use crate::ssh::types::{HostKeyVerificationMode, SshClientHandler};
use crate::terminal::encoding::TerminalEncoding;

use super::connect::{connect_plan_classified, enforce_host_key_policy};
use super::guard::AuthCooldownTracker;
use super::pool::{ConnectionKey, ConnectionPool};
use super::sudo::{redact_sudo_outcome, wrap_sudo_command};
use super::truncate::{OutputBuffer, StreamDecoder};
use super::{
    DEFAULT_MAX_OUTPUT_BYTES, DEFAULT_TIMEOUT_SECS, ExecOutcome, ExecRequest, MAX_MAX_OUTPUT_BYTES,
    MAX_STDIN_BYTES, MAX_TIMEOUT_SECS, MIN_MAX_OUTPUT_BYTES,
};

const CANCELLED: &str = "Command cancelled";
const TIMEOUT_KILL_GRACE: Duration = Duration::from_secs(2);

pub(super) struct PreparedRequest {
    command: String,
    timeout: Duration,
    max_output_bytes: usize,
    stdin: Zeroizing<Vec<u8>>,
}

/// Dependencies and connection policy for one remote command run.
pub(super) struct RunDeps<'a> {
    pub(super) connection: &'a ConnectionContext,
    pub(super) pool: &'a ConnectionPool,
    pub(super) auth_cooldown: &'a AuthCooldownTracker,
    pub(super) host_key_mode: HostKeyVerificationMode,
}

pub(super) async fn run_on_plan(
    connection: &ConnectionContext,
    pool: &ConnectionPool,
    auth_cooldown: &AuthCooldownTracker,
    plan: &SessionPlan,
    request: ExecRequest,
    sudo_password: Option<Zeroizing<String>>,
    cancel: watch::Receiver<bool>,
) -> Result<ExecOutcome, String> {
    let mode = enforce_host_key_policy(crate::ssh::host_key_policy::current());
    let deps = RunDeps {
        connection,
        pool,
        auth_cooldown,
        host_key_mode: mode,
    };
    run_on_plan_with_key_mode(deps, plan, request, sudo_password, cancel).await
}

pub(super) async fn run_on_plan_with_key_mode(
    deps: RunDeps<'_>,
    plan: &SessionPlan,
    request: ExecRequest,
    sudo_password: Option<Zeroizing<String>>,
    cancel: watch::Receiver<bool>,
) -> Result<ExecOutcome, String> {
    if *cancel.borrow() {
        return Err(CANCELLED.to_string());
    }
    deps.auth_cooldown
        .check(&request.host_id, std::time::Instant::now())?;
    let sudo = request.sudo;
    let prepared = prepare_request(&request, plan.encoding, sudo_password.as_ref())?;
    let key = ConnectionKey::for_plan(plan);
    let auth_cooldown = deps.auth_cooldown;
    let host_id = request.host_id.clone();
    let pooled = deps
        .pool
        .acquire(key, || async {
            match connect_plan_classified(deps.connection, plan, deps.host_key_mode).await {
                Ok(connection) => Ok(connection),
                Err(error) => {
                    if error.auth_failure {
                        auth_cooldown.record_auth_failure(&host_id, std::time::Instant::now());
                    }
                    Err(error.message)
                }
            }
        })
        .await?;
    auth_cooldown.record_success(&host_id);
    if *cancel.borrow() {
        return Err(CANCELLED.to_string());
    }
    let mut outcome =
        execute_command(pooled.handle().as_ref(), &prepared, plan.encoding, cancel).await?;
    if sudo {
        redact_sudo_outcome(&mut outcome, sudo_password.as_ref());
    }
    Ok(outcome)
}

pub(super) fn prepare_request(
    request: &ExecRequest,
    encoding: TerminalEncoding,
    sudo_password: Option<&Zeroizing<String>>,
) -> Result<PreparedRequest, String> {
    if request.sudo && request.stdin.is_some() {
        return Err("Elevated sudo commands cannot also accept stdin input.".to_string());
    }
    if request.command.trim().is_empty() {
        return Err("Command is required".to_string());
    }
    let timeout = Duration::from_secs(effective_timeout_secs(request.timeout_secs));
    let composed = compose_command(&request.command, request.cwd.as_deref());
    let (command, stdin) = if request.sudo {
        let command = wrap_sudo_command(&composed, sudo_password.is_some());
        let stdin = match sudo_password {
            Some(password) => Zeroizing::new(format!("{}\n", password.as_str()).into_bytes()),
            None => Zeroizing::new(Vec::new()),
        };
        (command, stdin)
    } else {
        (
            composed,
            Zeroizing::new(encode_stdin(request.stdin.as_deref(), encoding)?),
        )
    };
    Ok(PreparedRequest {
        command,
        timeout,
        max_output_bytes: effective_max_output_bytes(
            request.max_output_bytes,
            request.policy_max_output_bytes,
        ),
        stdin,
    })
}

pub(super) fn effective_timeout_secs(timeout_secs: Option<u64>) -> u64 {
    timeout_secs
        .unwrap_or(DEFAULT_TIMEOUT_SECS)
        .clamp(1, MAX_TIMEOUT_SECS)
}

pub(super) fn effective_max_output_bytes(
    requested: Option<usize>,
    policy_limit: Option<u64>,
) -> usize {
    let cap = policy_limit
        .map(|limit| {
            usize::try_from(limit)
                .unwrap_or(MAX_MAX_OUTPUT_BYTES)
                .clamp(MIN_MAX_OUTPUT_BYTES, MAX_MAX_OUTPUT_BYTES)
        })
        .unwrap_or(MAX_MAX_OUTPUT_BYTES);
    requested
        .unwrap_or(DEFAULT_MAX_OUTPUT_BYTES)
        .clamp(MIN_MAX_OUTPUT_BYTES, cap)
}

pub(super) fn compose_command(command: &str, cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.filter(|value| !value.trim().is_empty()) else {
        return command.to_string();
    };
    format!("cd {} && {command}", shell_path(cwd))
}

pub(super) fn encode_stdin(
    stdin: Option<&str>,
    encoding: TerminalEncoding,
) -> Result<Vec<u8>, String> {
    let Some(stdin) = stdin else {
        return Ok(Vec::new());
    };
    if stdin.len() > MAX_STDIN_BYTES {
        return Err(format!(
            "Standard input is {} bytes; the maximum is {MAX_STDIN_BYTES} bytes (64 KiB)",
            stdin.len()
        ));
    }
    Ok(encoding.encode_input(stdin.as_bytes()).into_owned())
}

enum StartOutcome {
    Started(Channel<Msg>),
    TimedOut,
    Cancelled,
}

async fn execute_command(
    handle: &Handle<SshClientHandler>,
    prepared: &PreparedRequest,
    encoding: TerminalEncoding,
    mut cancel: watch::Receiver<bool>,
) -> Result<ExecOutcome, String> {
    let started = tokio::time::Instant::now();
    let deadline = started + prepared.timeout;
    let mut channel = match start_channel(handle, prepared, deadline, &mut cancel).await? {
        StartOutcome::Started(channel) => channel,
        StartOutcome::TimedOut => return Ok(timed_out_outcome(started)),
        StartOutcome::Cancelled => return Err(CANCELLED.to_string()),
    };
    let collected = collect_channel(
        &mut channel,
        encoding,
        prepared.max_output_bytes,
        deadline,
        &mut cancel,
    )
    .await?;
    let stdout = collected.stdout.finish();
    let stderr = collected.stderr.finish();
    Ok(ExecOutcome {
        exit_status: collected.exit_status,
        signal: collected.signal,
        timed_out: collected.timed_out,
        stdout: stdout.text,
        stderr: stderr.text,
        stdout_truncated: stdout.truncated,
        stderr_truncated: stderr.truncated,
        duration_ms: elapsed_ms(started),
    })
}

async fn start_channel(
    handle: &Handle<SshClientHandler>,
    prepared: &PreparedRequest,
    deadline: tokio::time::Instant,
    cancel: &mut watch::Receiver<bool>,
) -> Result<StartOutcome, String> {
    let open = handle.channel_open_session();
    tokio::pin!(open);
    let channel = tokio::select! {
        biased;
        () = cancelled(cancel) => return Ok(StartOutcome::Cancelled),
        () = tokio::time::sleep_until(deadline) => return Ok(StartOutcome::TimedOut),
        result = &mut open => match result {
            Ok(channel) => channel,
            Err(error) => return Err(format!("Failed to open SSH channel: {error}")),
        },
    };

    let exec_result = {
        let exec = channel.exec(true, prepared.command.as_str());
        tokio::pin!(exec);
        tokio::select! {
            biased;
            () = cancelled(cancel) => {
                let _ = channel.close().await;
                return Ok(StartOutcome::Cancelled);
            }
            () = tokio::time::sleep_until(deadline) => {
                let _ = channel.close().await;
                return Ok(StartOutcome::TimedOut);
            }
            result = &mut exec => result,
        }
    };
    if let Err(error) = exec_result {
        let _ = channel.close().await;
        return Err(format!("Failed to run the command on the server: {error}"));
    }

    let feed_result = {
        let feed = async {
            if !prepared.stdin.is_empty() {
                channel.data(prepared.stdin.as_slice()).await?;
            }
            channel.eof().await
        };
        tokio::pin!(feed);
        tokio::select! {
            biased;
            () = cancelled(cancel) => {
                let _ = channel.close().await;
                return Ok(StartOutcome::Cancelled);
            }
            () = tokio::time::sleep_until(deadline) => {
                let _ = channel.close().await;
                return Ok(StartOutcome::TimedOut);
            }
            result = &mut feed => result,
        }
    };
    if let Err(error) = feed_result {
        let _ = channel.close().await;
        return Err(format!("Failed to send standard input: {error}"));
    }
    Ok(StartOutcome::Started(channel))
}

struct Collected {
    stdout: OutputBuffer,
    stderr: OutputBuffer,
    exit_status: Option<u32>,
    signal: Option<String>,
    timed_out: bool,
}

async fn collect_channel(
    channel: &mut Channel<Msg>,
    encoding: TerminalEncoding,
    max_output_bytes: usize,
    deadline: tokio::time::Instant,
    cancel: &mut watch::Receiver<bool>,
) -> Result<Collected, String> {
    let mut stdout = OutputBuffer::new(max_output_bytes);
    let mut stderr = OutputBuffer::new(max_output_bytes);
    let mut stdout_decoder = StreamDecoder::new(encoding);
    let mut stderr_decoder = StreamDecoder::new(encoding);
    let mut exit_status = None;
    let mut signal = None;
    let mut timed_out = false;
    let mut was_cancelled = false;

    loop {
        tokio::select! {
            biased;
            () = cancelled(cancel) => {
                was_cancelled = true;
                break;
            }
            () = tokio::time::sleep_until(deadline) => {
                timed_out = true;
                break;
            }
            message = channel.wait() => {
                let Some(message) = message else { break; };
                match message {
                    ChannelMsg::Data { data } => {
                        let decoded = stdout_decoder.decode(&data);
                        stdout.push_str(&decoded);
                    }
                    ChannelMsg::ExtendedData { data, .. } => {
                        let decoded = stderr_decoder.decode(&data);
                        stderr.push_str(&decoded);
                    }
                    ChannelMsg::ExitStatus { exit_status: status } => {
                        exit_status = Some(status);
                    }
                    ChannelMsg::ExitSignal { signal_name, error_message, .. } => {
                        signal = Some(format_signal(&signal_name, &error_message));
                    }
                    ChannelMsg::Close | ChannelMsg::Failure => break,
                    _ => {}
                }
            }
        }
    }

    stdout.push_str(&stdout_decoder.finish());
    stderr.push_str(&stderr_decoder.finish());
    if was_cancelled {
        let _ = channel.signal(Sig::TERM).await;
        let _ = channel.close().await;
        return Err(CANCELLED.to_string());
    }
    if timed_out {
        terminate_timed_out(channel).await;
    } else {
        let _ = channel.close().await;
    }
    Ok(Collected {
        stdout,
        stderr,
        exit_status,
        signal,
        timed_out,
    })
}

async fn terminate_timed_out(channel: &mut Channel<Msg>) {
    let _ = channel.signal(Sig::TERM).await;
    // Give a cooperative command a moment to exit after SIGTERM before
    // closing the channel, as the MCP timeout behavior specifies.
    let _ = tokio::time::timeout(TIMEOUT_KILL_GRACE, async {
        while let Some(message) = channel.wait().await {
            if matches!(message, ChannelMsg::Close | ChannelMsg::Failure) {
                break;
            }
        }
    })
    .await;
    let _ = channel.close().await;
}

fn format_signal(signal: &Sig, error_message: &str) -> String {
    let name = signal_name(signal);
    if error_message.is_empty() {
        name
    } else {
        format!("{name} ({error_message})")
    }
}

fn signal_name(signal: &Sig) -> String {
    match signal {
        Sig::ABRT => "SIGABRT".to_string(),
        Sig::ALRM => "SIGALRM".to_string(),
        Sig::FPE => "SIGFPE".to_string(),
        Sig::HUP => "SIGHUP".to_string(),
        Sig::ILL => "SIGILL".to_string(),
        Sig::INT => "SIGINT".to_string(),
        Sig::KILL => "SIGKILL".to_string(),
        Sig::PIPE => "SIGPIPE".to_string(),
        Sig::QUIT => "SIGQUIT".to_string(),
        Sig::SEGV => "SIGSEGV".to_string(),
        Sig::TERM => "SIGTERM".to_string(),
        Sig::USR1 => "SIGUSR1".to_string(),
        Sig::Custom(name) if name.starts_with("SIG") => name.clone(),
        Sig::Custom(name) => format!("SIG{name}"),
    }
}

fn timed_out_outcome(started: tokio::time::Instant) -> ExecOutcome {
    ExecOutcome {
        exit_status: None,
        signal: None,
        timed_out: true,
        stdout: String::new(),
        stderr: String::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: elapsed_ms(started),
    }
}

fn elapsed_ms(started: tokio::time::Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}
