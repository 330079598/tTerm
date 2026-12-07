//! A bounded mailbox of shell prompts, directories and agent reports.
//!
//! The parser thread sees every output chunk, including the prompt a shell
//! prints immediately after it starts. An `AgentResume` controller attaches
//! after the session exists, so the mailbox keeps a short backlog and replays
//! it on attach instead of losing the first prompt in that window.
//!
//! A full queue or a full backlog loses reports. The prompt signal and a loss
//! flag are updated on the parser thread instead of through the queue, so a
//! lost command-start mark can never make the controller act on an old
//! prompt.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use tokio::sync::{broadcast, mpsc};
use tterm_terminal::command_mark::CommandMark;
use tterm_terminal::command_marks::{ShellPromptState, parse_command_mark};
use tterm_terminal::session_reports::{SessionReport, SessionReportScanner};

use crate::terminal_demo::injection::ComposerPromptEvent;

/// The most reports waiting for the UI thread.
const QUEUE_CAPACITY: usize = 256;
/// The most reports kept before a controller attaches.
const BACKLOG_CAPACITY: usize = 64;
/// The most prompt events kept for a command composer that falls behind.
const PROMPT_CHANNEL_CAPACITY: usize = 64;
/// The most reports kept for the announcement controller, which only needs
/// the newest ones it has not read yet.
const ATTENTION_CHANNEL_CAPACITY: usize = 256;
/// The most payload bytes kept for one command mark.
const MAX_MARK_PAYLOAD_BYTES: usize = 4096;
/// The OSC codes that carry a `D;<status>` command mark.
const MARK_OSC_CODES: [u32; 2] = [133, 633];

/// Shell reports for one session generation.
pub(crate) struct Reports {
    inner: Mutex<Inner>,
    at_prompt: Arc<AtomicBool>,
    /// Whether the shell has reported any prompt or command mark at all.
    marked: AtomicBool,
    lost: Arc<AtomicBool>,
    prompts: broadcast::Sender<ComposerPromptEvent>,
    /// Every report, for the announcement controller. A second,
    /// non-destructive consumer beside the agent-resume receiver.
    attention: broadcast::Sender<SessionReport>,
}

struct Inner {
    scanner: SessionReportScanner,
    /// Reads the exit status the report scanner drops from `D` marks.
    marks: MarkScanner,
    sender: Option<mpsc::Sender<SessionReport>>,
    backlog: VecDeque<SessionReport>,
    /// The status the newest `D` mark reported, for the next prompt.
    last_exit: Option<i64>,
    /// The directory the newest `Cwd` report named.
    ///
    /// Any reader can ask for it, so a tab that follows the shell's directory
    /// never has to take the `AgentResume` receiver away from the controller.
    latest_cwd: Option<String>,
}

impl Reports {
    /// Creates an empty mailbox.
    pub(crate) fn new() -> Self {
        let (prompts, _) = broadcast::channel(PROMPT_CHANNEL_CAPACITY);
        let (attention, _) = broadcast::channel(ATTENTION_CHANNEL_CAPACITY);
        Self {
            inner: Mutex::new(Inner {
                scanner: SessionReportScanner::new(),
                marks: MarkScanner::default(),
                sender: None,
                backlog: VecDeque::new(),
                last_exit: None,
                latest_cwd: None,
            }),
            at_prompt: Arc::new(AtomicBool::new(false)),
            marked: AtomicBool::new(false),
            lost: Arc::new(AtomicBool::new(false)),
            prompts,
            attention,
        }
    }

    /// Scans one applied output chunk and delivers every report it contains.
    pub(crate) fn observe(&self, bytes: &[u8]) {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        for mark in inner.marks.scan(bytes) {
            if let CommandMark::Done { exit_code } = mark {
                inner.last_exit = exit_code;
            }
        }
        let reports = inner.scanner.scan(bytes);
        let mut events = Vec::new();
        for report in reports {
            match &report {
                SessionReport::Prompt => {
                    self.at_prompt.store(true, Ordering::Release);
                    self.marked.store(true, Ordering::Release);
                    events.push(ComposerPromptEvent::Prompt {
                        exit_code: inner.last_exit.take(),
                    });
                }
                SessionReport::CommandStarted => {
                    self.at_prompt.store(false, Ordering::Release);
                    events.push(ComposerPromptEvent::CommandStarted);
                }
                SessionReport::Cwd(directory) => inner.latest_cwd = Some(directory.clone()),
                // The session layer announces these itself; the model keeps
                // only what places its own rows.
                SessionReport::AgentReport(_)
                | SessionReport::OsReport(_)
                | SessionReport::OscNotification { .. }
                | SessionReport::CommandDone { .. }
                | SessionReport::CommandLine(_) => {}
            }
            // A subscriber that has not attached yet cannot exist; the
            // controller subscribes when its tab opens.
            let _ = self.attention.send(report.clone());
            inner.publish(report, &self.lost);
        }
        drop(inner);
        for event in events {
            // A composer that has not subscribed yet simply misses the event.
            let _ = self.prompts.send(event);
        }
    }

    /// Whether the newest prompt or command-start mark says the shell waits
    /// for input, read without taking the report receiver.
    pub(crate) fn at_prompt(&self) -> bool {
        self.at_prompt.load(Ordering::Acquire)
    }

    /// The directory the shell last reported, read without taking the report
    /// receiver.
    pub(crate) fn latest_cwd(&self) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.latest_cwd.clone()
    }

    /// Subscribes to prompt and command-start marks for the command composer.
    ///
    /// This is a second, non-destructive consumer: it never takes the backlog
    /// or the receiver [`Reports::attach`] hands the agent-resume controller,
    /// so both see every mark. Events published before the subscription are
    /// not replayed; a composer that needs the current state asks for
    /// [`Reports::prompt_state`] first.
    pub(crate) fn subscribe_prompts(&self) -> broadcast::Receiver<ComposerPromptEvent> {
        self.prompts.subscribe()
    }

    /// Subscribes to every report for the window's announcement controller.
    ///
    /// Like [`Reports::subscribe_prompts`], this consumer never takes the
    /// backlog or the receiver [`Reports::attach`] hands the agent-resume
    /// controller. Reports published before this call are not replayed.
    pub(crate) fn subscribe_attention(&self) -> broadcast::Receiver<SessionReport> {
        self.attention.subscribe()
    }

    /// Where input would go as far as the prompt and command marks tell.
    pub(crate) fn prompt_state(&self) -> ShellPromptState {
        if !self.marked.load(Ordering::Acquire) {
            ShellPromptState::Unmarked
        } else if self.at_prompt.load(Ordering::Acquire) {
            ShellPromptState::Prompt
        } else {
            ShellPromptState::Busy
        }
    }

    /// Whether the shell has reported at least one prompt mark.
    pub(crate) fn has_command_marks(&self) -> bool {
        self.prompt_state() != ShellPromptState::Unmarked
    }

    /// Takes the backlog and starts delivering live reports to the returned
    /// receiver, together with the signals the controller reads directly.
    ///
    /// Calling this again replaces the previous receiver. A backlog that
    /// overflowed before this call stays marked as lost.
    pub(crate) fn attach(
        &self,
    ) -> (
        Vec<SessionReport>,
        mpsc::Receiver<SessionReport>,
        ReportsSignal,
    ) {
        let (sender, receiver) = mpsc::channel(QUEUE_CAPACITY);
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let backlog = inner.backlog.drain(..).collect();
        inner.sender = Some(sender);
        let signal = ReportsSignal {
            at_prompt: Arc::clone(&self.at_prompt),
            lost: Arc::clone(&self.lost),
        };
        (backlog, receiver, signal)
    }
}

impl Inner {
    fn publish(&mut self, report: SessionReport, lost: &AtomicBool) {
        let Some(sender) = &self.sender else {
            if self.backlog.len() == BACKLOG_CAPACITY {
                self.backlog.pop_front();
                lost.store(true, Ordering::Release);
            }
            self.backlog.push_back(report);
            return;
        };
        match sender.try_send(report) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                lost.store(true, Ordering::Release);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.sender = None;
            }
        }
    }
}

/// Reads the exit status of OSC 133 and OSC 633 `D` marks across chunk
/// splits.
///
/// The session report scanner keeps the prompt and command-start reports but
/// not the status a `D` mark carries, and its framing is private to the
/// terminal crate. This scanner recognizes just those marks, drops every other
/// OSC string, and bounds the payload it keeps.
#[derive(Default)]
struct MarkScanner {
    state: ScanState,
    code: u32,
    code_digits: u8,
    payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ScanState {
    #[default]
    Ground,
    /// Saw ESC; `]` starts an OSC string.
    Escape,
    /// Reading the numeric OSC code.
    Code,
    /// Keeping the payload of an OSC 133 or OSC 633 string.
    Payload,
    /// Saw ESC inside a kept payload.
    PayloadEscape,
    /// Dropping an OSC string whose code is not a command mark.
    Skip,
    /// Saw ESC inside a dropped OSC string.
    SkipEscape,
}

impl MarkScanner {
    fn scan(&mut self, bytes: &[u8]) -> Vec<CommandMark> {
        let mut marks = Vec::new();
        for &byte in bytes {
            if let Some(mark) = self.feed(byte) {
                marks.push(mark);
            }
        }
        marks
    }

    fn feed(&mut self, byte: u8) -> Option<CommandMark> {
        match self.state {
            ScanState::Ground => {
                if byte == 0x1b {
                    self.state = ScanState::Escape;
                }
            }
            ScanState::Escape => {
                if byte == b']' {
                    self.state = ScanState::Code;
                    self.code = 0;
                    self.code_digits = 0;
                } else if byte != 0x1b {
                    self.state = ScanState::Ground;
                }
            }
            ScanState::Code => {
                if byte.is_ascii_digit() && self.code_digits < 9 {
                    self.code = self
                        .code
                        .saturating_mul(10)
                        .saturating_add(u32::from(byte - b'0'));
                    self.code_digits += 1;
                } else if byte == b';'
                    && self.code_digits > 0
                    && MARK_OSC_CODES.contains(&self.code)
                {
                    self.payload.clear();
                    self.state = ScanState::Payload;
                } else {
                    self.state = if byte == 0x1b {
                        ScanState::SkipEscape
                    } else {
                        ScanState::Skip
                    };
                }
            }
            ScanState::Payload => {
                if byte == 0x07 {
                    self.state = ScanState::Ground;
                    return self.mark();
                }
                if byte == 0x1b {
                    self.state = ScanState::PayloadEscape;
                } else if self.payload.len() < MAX_MARK_PAYLOAD_BYTES {
                    self.payload.push(byte);
                }
            }
            ScanState::PayloadEscape => {
                if byte == b'\\' {
                    self.state = ScanState::Ground;
                    return self.mark();
                }
                if byte != 0x1b {
                    // An ESC that does not terminate the string is part of it.
                    if self.payload.len() + 2 <= MAX_MARK_PAYLOAD_BYTES {
                        self.payload.push(0x1b);
                        self.payload.push(byte);
                    }
                    self.state = ScanState::Payload;
                }
            }
            ScanState::Skip => {
                if byte == 0x07 {
                    self.state = ScanState::Ground;
                } else if byte == 0x1b {
                    self.state = ScanState::SkipEscape;
                }
            }
            ScanState::SkipEscape => {
                if byte == b'\\' {
                    self.state = ScanState::Ground;
                } else if byte != 0x1b {
                    self.state = ScanState::Skip;
                }
            }
        }
        None
    }

    fn mark(&mut self) -> Option<CommandMark> {
        parse_command_mark(String::from_utf8_lossy(&self.payload).as_ref())
    }
}

/// The report state a controller reads without waiting for the queue.
///
/// The parser updates both flags synchronously, so a dropped report cannot
/// leave the prompt state stale.
#[derive(Clone)]
pub(crate) struct ReportsSignal {
    at_prompt: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
}

impl ReportsSignal {
    /// Whether the newest prompt or command-start mark says the shell waits
    /// for input.
    pub(crate) fn at_prompt(&self) -> bool {
        self.at_prompt.load(Ordering::Acquire)
    }

    /// Whether this generation lost at least one report.
    pub(crate) fn lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::{Reports, ReportsSignal};
    use crate::terminal_demo::injection::ComposerPromptEvent;
    use tterm_terminal::command_marks::ShellPromptState;
    use tterm_terminal::session_reports::SessionReport;

    #[test]
    fn a_report_seen_before_attach_is_replayed() {
        let reports = Reports::new();
        reports.observe(b"\x1b]133;A\x07");
        let (backlog, _receiver, signal) = reports.attach();
        assert_eq!(backlog, vec![SessionReport::Prompt]);
        assert!(signal.at_prompt());
        assert!(!signal.lost());
    }

    #[test]
    fn live_reports_arrive_in_order_and_survive_chunk_splits() {
        let reports = Reports::new();
        let (backlog, mut receiver, _signal) = reports.attach();
        assert!(backlog.is_empty());
        reports.observe(b"\x1b]7;file:///work\x07\x1b]133;");
        reports.observe(b"A\x07");
        assert_eq!(
            receiver.try_recv().expect("cwd"),
            SessionReport::Cwd("/work".to_string())
        );
        assert_eq!(receiver.try_recv().expect("prompt"), SessionReport::Prompt);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_dropped_command_start_still_clears_the_live_prompt_signal() {
        let reports = Reports::new();
        let (_backlog, _receiver, signal) = reports.attach();
        let mut directory = Vec::new();
        for _ in 0..super::QUEUE_CAPACITY {
            directory.extend_from_slice(b"\x1b]7;file:///work\x07");
        }
        reports.observe(&directory);
        reports.observe(b"\x1b]133;A\x07");
        reports.observe(b"\x1b]133;C\x07");
        assert!(signal.lost());
        assert!(
            !signal.at_prompt(),
            "the dropped command start must still stop a stale send"
        );
    }

    #[test]
    fn the_latest_reported_directory_is_kept_without_taking_a_receiver() {
        let reports = Reports::new();
        assert_eq!(reports.latest_cwd(), None);
        reports.observe(b"\x1b]7;file:///work\x07");
        assert_eq!(reports.latest_cwd().as_deref(), Some("/work"));
        reports.observe(b"\x1b]7;file:///work/sub\x07");
        assert_eq!(reports.latest_cwd().as_deref(), Some("/work/sub"));
        // A report published before attach still reaches the controller, and
        // reading the directory does not consume it.
        let (backlog, _receiver, _signal) = reports.attach();
        assert_eq!(
            backlog,
            vec![
                SessionReport::Cwd("/work".to_string()),
                SessionReport::Cwd("/work/sub".to_string()),
            ]
        );
    }

    #[test]
    fn the_prompt_signal_is_readable_without_a_receiver() {
        let reports = Reports::new();
        assert!(!reports.at_prompt());
        reports.observe(b"\x1b]133;A\x07");
        assert!(reports.at_prompt());
        reports.observe(b"\x1b]133;C\x07");
        assert!(!reports.at_prompt());
    }

    #[test]
    fn an_overfull_backlog_is_marked_lost_before_attach() {
        let reports = Reports::new();
        let mut directory = Vec::new();
        for _ in 0..=super::BACKLOG_CAPACITY {
            directory.extend_from_slice(b"\x1b]7;file:///work\x07");
        }
        reports.observe(&directory);
        let (backlog, _receiver, signal) = reports.attach();
        assert_eq!(backlog.len(), super::BACKLOG_CAPACITY);
        assert!(signal.lost());
    }

    #[test]
    fn the_signal_is_shared_with_every_attach() {
        let reports = Reports::new();
        let (_backlog, _receiver, first) = reports.attach();
        let (_backlog, _receiver, second) = reports.attach();
        assert!(same_signal(&first, &second));
        reports.observe(b"\x1b]133;A\x07");
        assert!(first.at_prompt());
        assert!(second.at_prompt());
    }

    #[test]
    fn a_composer_subscription_hears_marks_without_taking_the_agent_reports() {
        let reports = Reports::new();
        let (backlog, mut receiver, _signal) = reports.attach();
        assert!(backlog.is_empty());
        let mut prompts = reports.subscribe_prompts();

        reports.observe(b"\x1b]7;file:///work\x07\x1b]133;A\x07");
        assert_eq!(
            prompts.try_recv().expect("prompt"),
            ComposerPromptEvent::Prompt { exit_code: None }
        );
        assert_eq!(
            receiver.try_recv().expect("cwd"),
            SessionReport::Cwd("/work".to_string())
        );
        assert_eq!(
            receiver.try_recv().expect("prompt report"),
            SessionReport::Prompt
        );

        reports.observe(b"\x1b]133;C\x07");
        assert_eq!(
            prompts.try_recv().expect("command started"),
            ComposerPromptEvent::CommandStarted
        );
        reports.observe(b"\x1b]133;D;7\x07");
        reports.observe(b"\x1b]133;A\x07");
        assert_eq!(
            prompts.try_recv().expect("prompt after the command"),
            ComposerPromptEvent::Prompt { exit_code: Some(7) }
        );
        // The agent-resume receiver sees the same marks, not fewer: the done
        // mark arrives before the prompt that follows it.
        assert_eq!(
            receiver.try_recv().expect("command start"),
            SessionReport::CommandStarted
        );
        assert_eq!(
            receiver.try_recv().expect("command done"),
            SessionReport::CommandDone { exit_code: Some(7) }
        );
        assert_eq!(
            receiver.try_recv().expect("next prompt"),
            SessionReport::Prompt
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn a_command_status_split_across_chunks_still_reaches_the_next_prompt() {
        let reports = Reports::new();
        let mut prompts = reports.subscribe_prompts();
        reports.observe(b"\x1b]633;D;");
        reports.observe(b"42\x07");
        reports.observe(b"\x1b]633;A\x07");
        assert_eq!(
            prompts.try_recv().expect("prompt"),
            ComposerPromptEvent::Prompt {
                exit_code: Some(42)
            }
        );

        reports.observe(b"\x1b]133;D;9\x1b\\");
        reports.observe(b"\x1b]133;A\x07");
        assert_eq!(
            prompts.try_recv().expect("prompt after ST"),
            ComposerPromptEvent::Prompt { exit_code: Some(9) }
        );
    }

    #[test]
    fn other_control_strings_never_become_a_command_status() {
        let reports = Reports::new();
        let mut prompts = reports.subscribe_prompts();
        reports.observe(b"\x1b]0;title\x07\x07\x1b]133;A\x07");
        assert_eq!(
            prompts.try_recv().expect("prompt"),
            ComposerPromptEvent::Prompt { exit_code: None }
        );
        assert!(prompts.try_recv().is_err());
    }

    #[test]
    fn the_prompt_state_counts_only_marked_shells() {
        let reports = Reports::new();
        assert_eq!(reports.prompt_state(), ShellPromptState::Unmarked);
        assert!(!reports.has_command_marks());
        reports.observe(b"\x1b]133;A\x07");
        assert_eq!(reports.prompt_state(), ShellPromptState::Prompt);
        assert!(reports.has_command_marks());
        reports.observe(b"\x1b]133;C\x07");
        assert_eq!(reports.prompt_state(), ShellPromptState::Busy);
    }

    #[test]
    fn the_attention_subscription_hears_reports_without_taking_the_other_channels() {
        let reports = Reports::new();
        let (backlog, mut receiver, _signal) = reports.attach();
        assert!(backlog.is_empty());
        let mut prompts = reports.subscribe_prompts();
        let mut attention = reports.subscribe_attention();

        reports.observe(b"\x1b]9;Build done\x07");
        assert_eq!(
            attention.try_recv().expect("osc 9"),
            SessionReport::OscNotification {
                code: 9,
                data: "Build done".to_string(),
            }
        );
        assert_eq!(
            receiver
                .try_recv()
                .expect("the primary receiver keeps osc 9"),
            SessionReport::OscNotification {
                code: 9,
                data: "Build done".to_string(),
            }
        );

        reports.observe(b"\x1b]633;E;ls -la\x07");
        assert_eq!(
            attention.try_recv().expect("the command line"),
            SessionReport::CommandLine("ls -la".to_string())
        );
        reports.observe(b"\x1b]133;D;3\x07\x1b]133;A\x07");
        assert_eq!(
            attention.try_recv().expect("the done mark"),
            SessionReport::CommandDone { exit_code: Some(3) }
        );
        assert_eq!(
            attention.try_recv().expect("the prompt"),
            SessionReport::Prompt
        );
        // The composer still hears the prompt, with the status the done mark
        // carried, and the agent-resume receiver keeps both marks.
        assert_eq!(
            prompts.try_recv().expect("composer prompt"),
            ComposerPromptEvent::Prompt { exit_code: Some(3) }
        );
        assert_eq!(
            receiver.try_recv().expect("the command line"),
            SessionReport::CommandLine("ls -la".to_string())
        );
        assert_eq!(
            receiver.try_recv().expect("the done mark"),
            SessionReport::CommandDone { exit_code: Some(3) }
        );
        assert_eq!(
            receiver.try_recv().expect("the prompt"),
            SessionReport::Prompt
        );
        assert!(attention.try_recv().is_err());
        assert!(receiver.try_recv().is_err());
    }

    fn same_signal(first: &ReportsSignal, second: &ReportsSignal) -> bool {
        std::sync::Arc::ptr_eq(&first.at_prompt, &second.at_prompt)
    }
}
