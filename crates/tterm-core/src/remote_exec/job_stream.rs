//! Bounded per-stream output retention and the background job collector.
//!
//! Each stream keeps at most the last 1 MiB of decoded, redacted text while
//! tracking absolute byte offsets so a poll cursor can detect a gap, report
//! how many bytes were dropped and continue from the retained start.

use russh::client::Msg;
use russh::{Channel, ChannelMsg, Sig};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::mcp::redact::StreamRedactor;
use crate::sftp::internal::exec::cancelled;
use crate::terminal::encoding::TerminalEncoding;

use super::jobs::{JobShared, JobStatus, MAX_RETAINED_JOB_OUTPUT_BYTES, effective_max_bytes};
use super::truncate::StreamDecoder;

const TIMEOUT_KILL_GRACE: Duration = Duration::from_secs(2);

/// One chunk read from a retained stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRead {
    /// The new text starting at the requested or clamped offset.
    pub text: String,
    /// The absolute offset immediately after `text`.
    pub next_offset: u64,
    /// Whether older bytes before the requested offset had already been dropped.
    pub truncated: bool,
    /// How many bytes were dropped between the requested offset and the retained
    /// start.
    pub dropped_bytes: u64,
}

/// Decoded output for one stream, keeping only the most recent 1 MiB.
#[derive(Debug, Clone, Default)]
pub struct StreamWindow {
    buffer: String,
    start: u64,
}

impl StreamWindow {
    /// Creates an empty stream window.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends text and trims the oldest bytes, never splitting a character.
    pub fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.buffer.push_str(text);
        let limit = MAX_RETAINED_JOB_OUTPUT_BYTES;
        if self.buffer.len() <= limit {
            return;
        }
        let mut cut = self.buffer.len() - limit;
        while cut < self.buffer.len() && !self.buffer.is_char_boundary(cut) {
            cut += 1;
        }
        self.buffer.drain(..cut);
        self.start = self.start.saturating_add(cut as u64);
    }

    /// The absolute byte offset of the first retained byte.
    pub fn start_offset(&self) -> u64 {
        self.start
    }

    /// The absolute byte offset immediately after the retained text.
    pub fn end_offset(&self) -> u64 {
        self.start + self.buffer.len() as u64
    }

    /// Reads at most `max_bytes` starting at `offset`, clamping a stale offset
    /// to the retained start and reporting the gap.
    pub fn read(&self, offset: u64, max_bytes: usize) -> Result<StreamRead, String> {
        if offset > self.end_offset() {
            return Err("The cursor is ahead of the job output.".to_string());
        }
        let truncated = offset < self.start;
        let dropped_bytes = self.start.saturating_sub(offset);
        let clamped = offset.max(self.start);
        let relative = (clamped - self.start) as usize;
        if relative > self.buffer.len() || !self.buffer.is_char_boundary(relative) {
            return Err("The cursor is not valid.".to_string());
        }
        let available = &self.buffer[relative..];
        let length = prefix_len(available, max_bytes);
        Ok(StreamRead {
            text: available[..length].to_string(),
            next_offset: clamped + length as u64,
            truncated,
            dropped_bytes,
        })
    }
}

fn prefix_len(text: &str, max: usize) -> usize {
    let mut len = max.min(text.len());
    while len > 0 && !text.is_char_boundary(len) {
        len -= 1;
    }
    len
}

/// Polls a shared job state at the requested cursor and byte budget.
pub(super) fn poll_shared(
    job_id: &str,
    shared: &JobShared,
    cursor: Option<&str>,
    max_bytes: usize,
) -> Result<super::jobs::JobPoll, String> {
    let max_bytes = effective_max_bytes(Some(max_bytes));
    let (stdout_offset, stderr_offset) = match cursor {
        None => (0, 0),
        Some(cursor) => {
            let parsed = super::jobs::decode_job_cursor(cursor)?;
            if parsed.job_id != job_id {
                return Err("The cursor belongs to another job.".to_string());
            }
            (parsed.stdout_offset, parsed.stderr_offset)
        }
    };
    let state = shared.lock_state();
    let stdout = state.stdout.read(stdout_offset, max_bytes)?;
    let stderr = state.stderr.read(stderr_offset, max_bytes)?;
    let snapshot = state.snapshot();
    drop(state);
    Ok(super::jobs::JobPoll {
        job_id: job_id.to_string(),
        stdout: stdout.text,
        stderr: stderr.text,
        next_cursor: super::jobs::encode_job_cursor(job_id, stdout.next_offset, stderr.next_offset),
        status: snapshot.status,
        exit_status: snapshot.exit_status,
        signal: snapshot.signal,
        timed_out: snapshot.timed_out,
        stdout_truncated: stdout.truncated,
        stderr_truncated: stderr.truncated,
        stdout_dropped_bytes: stdout.dropped_bytes,
        stderr_dropped_bytes: stderr.dropped_bytes,
    })
}

/// Everything a background collector needs after the command has started.
pub(super) struct CollectorInput {
    pub(super) channel: Channel<Msg>,
    pub(super) encoding: TerminalEncoding,
    pub(super) secrets: Vec<String>,
    pub(super) deadline: Instant,
    pub(super) shared: std::sync::Arc<JobShared>,
    pub(super) cancel: watch::Receiver<bool>,
}

enum StreamKind {
    Stdout,
    Stderr,
}

struct Collector {
    input: CollectorInput,
    stdout_decoder: Option<StreamDecoder>,
    stderr_decoder: Option<StreamDecoder>,
    stdout_redactor: Option<StreamRedactor>,
    stderr_redactor: Option<StreamRedactor>,
    exit_status: Option<u32>,
    signal: Option<String>,
}

impl Collector {
    fn new(input: CollectorInput) -> Self {
        let stdout_decoder = StreamDecoder::new(input.encoding);
        let stderr_decoder = StreamDecoder::new(input.encoding);
        let stdout_redactor = Some(StreamRedactor::new(&input.secrets));
        let stderr_redactor = Some(StreamRedactor::new(&input.secrets));
        Self {
            input,
            stdout_decoder: Some(stdout_decoder),
            stderr_decoder: Some(stderr_decoder),
            stdout_redactor,
            stderr_redactor,
            exit_status: None,
            signal: None,
        }
    }

    async fn run(mut self) {
        let end_reason = self.collect().await;
        if let EndReason::Cancelled = end_reason {
            self.stop_gracefully(Sig::TERM).await;
        } else if let EndReason::TimedOut = end_reason {
            self.stop_gracefully(Sig::TERM).await;
        }
        let _ = self.input.channel.close().await;
        self.finalize(end_reason);
    }

    async fn collect(&mut self) -> EndReason {
        loop {
            tokio::select! {
                biased;
                () = cancelled(&mut self.input.cancel) => return EndReason::Cancelled,
                () = tokio::time::sleep_until(self.input.deadline) => return EndReason::TimedOut,
                message = self.input.channel.wait() => {
                    let Some(message) = message else { return EndReason::Finished; };
                    if self.apply_message(message) {
                        return EndReason::Finished;
                    }
                }
            }
        }
    }

    /// Returns true when the channel signalled its end.
    fn apply_message(&mut self, message: ChannelMsg) -> bool {
        match message {
            ChannelMsg::Data { data } => {
                let decoded = self
                    .stdout_decoder
                    .as_mut()
                    .map(|decoder| decoder.decode(&data))
                    .unwrap_or_default();
                self.push_decoded(StreamKind::Stdout, &decoded);
                false
            }
            ChannelMsg::ExtendedData { data, .. } => {
                let decoded = self
                    .stderr_decoder
                    .as_mut()
                    .map(|decoder| decoder.decode(&data))
                    .unwrap_or_default();
                self.push_decoded(StreamKind::Stderr, &decoded);
                false
            }
            ChannelMsg::ExitStatus { exit_status } => {
                self.exit_status = Some(exit_status);
                false
            }
            ChannelMsg::ExitSignal {
                signal_name,
                error_message,
                ..
            } => {
                self.signal = Some(format_signal(&signal_name, &error_message));
                false
            }
            ChannelMsg::Close | ChannelMsg::Failure => true,
            _ => false,
        }
    }

    async fn stop_gracefully(&mut self, signal: Sig) {
        let _ = self.input.channel.signal(signal).await;
        let grace = tokio::time::sleep(TIMEOUT_KILL_GRACE);
        tokio::pin!(grace);
        loop {
            tokio::select! {
                biased;
                () = &mut grace => break,
                message = self.input.channel.wait() => {
                    let Some(message) = message else { break; };
                    if self.apply_message(message) {
                        break;
                    }
                }
            }
        }
    }

    fn push_decoded(&mut self, kind: StreamKind, decoded: &str) {
        match kind {
            StreamKind::Stdout => {
                let Some(redactor) = self.stdout_redactor.as_mut() else {
                    return;
                };
                let text = redactor.push(decoded);
                if !text.is_empty() {
                    self.input.shared.append_stdout(&text);
                }
            }
            StreamKind::Stderr => {
                let Some(redactor) = self.stderr_redactor.as_mut() else {
                    return;
                };
                let text = redactor.push(decoded);
                if !text.is_empty() {
                    self.input.shared.append_stderr(&text);
                }
            }
        }
    }

    fn finalize(mut self, reason: EndReason) {
        let stdout_tail = self
            .stdout_decoder
            .take()
            .map(StreamDecoder::finish)
            .unwrap_or_default();
        let stderr_tail = self
            .stderr_decoder
            .take()
            .map(StreamDecoder::finish)
            .unwrap_or_default();
        self.flush_tail(StreamKind::Stdout, &stdout_tail);
        self.flush_tail(StreamKind::Stderr, &stderr_tail);
        let (status, signal, timed_out) = match reason {
            EndReason::Cancelled => (JobStatus::Cancelled, self.signal.take(), false),
            EndReason::TimedOut => (JobStatus::TimedOut, self.signal.take(), true),
            EndReason::Finished => {
                if self.signal.is_some() {
                    (JobStatus::Signaled, self.signal.take(), false)
                } else {
                    (JobStatus::Exited, None, false)
                }
            }
        };
        self.input
            .shared
            .finish(status, self.exit_status, signal, timed_out);
    }

    fn flush_tail(&mut self, kind: StreamKind, decoded: &str) {
        match kind {
            StreamKind::Stdout => {
                let Some(mut redactor) = self.stdout_redactor.take() else {
                    return;
                };
                let mut text = redactor.push(decoded);
                text.push_str(&redactor.finish());
                if !text.is_empty() {
                    self.input.shared.append_stdout(&text);
                }
            }
            StreamKind::Stderr => {
                let Some(mut redactor) = self.stderr_redactor.take() else {
                    return;
                };
                let mut text = redactor.push(decoded);
                text.push_str(&redactor.finish());
                if !text.is_empty() {
                    self.input.shared.append_stderr(&text);
                }
            }
        }
    }
}

enum EndReason {
    Finished,
    Cancelled,
    TimedOut,
}

/// Runs the background collector for a started job.
pub(super) async fn collect_job(input: CollectorInput) {
    Collector::new(input).run().await;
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
