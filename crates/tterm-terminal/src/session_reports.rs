//! Bounded recognition of shell-integration and agent reports.
//!
//! The model keeps the escape sequences out of the screen, but the session
//! needs more of them: a prompt mark, the command a shell reports, when one
//! finished and how, an AI agent's report, a program's notification request,
//! and the shell's working directory. This scanner shares the bounded
//! control-string framing with the OSC 52 and mouse scanners, so a chunk split,
//! an overlong payload, or an invalid code never becomes a second parser.

use crate::command_mark::CommandMark;
use crate::command_marks::parse_command_mark;
use crate::control_strings::{CompletedControlString, ControlStringFramer};
use crate::terminal_command_capture::parse_shell_integration_command;
use crate::terminal_cwd::parse_cwd_report;

/// The OSC codes this scanner keeps.
const REPORT_OSC_CODES: [u16; 6] = [7, 9, 99, 133, 633, 777];

/// The most payload bytes kept for one report.
///
/// Agent reports carry a percent-encoded directory, which the core parser
/// bounds at 16 KiB after decoding. Keeping a little more here lets an
/// invalid report be rejected as a whole instead of treated as a valid
/// prefix.
const MAX_REPORT_PAYLOAD_BYTES: usize = 32 * 1024;

/// The most payload bytes kept for one command mark.
const MAX_COMMAND_MARK_PAYLOAD_BYTES: usize = 4 * 1024;

/// The OSC codes command marks use, as the bounded framer stores them.
const COMMAND_MARK_OSC_CODES: [u16; 2] = [
    crate::command_marks::COMMAND_MARK_OSC_CODES[0] as u16,
    crate::command_marks::COMMAND_MARK_OSC_CODES[1] as u16,
];

/// A report the session needs from the output stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionReport {
    /// A complete OSC 777 payload that starts with `tterm-agent;`.
    AgentReport(String),
    /// A complete `OSC 777;tterm-os;<ID>;<ID_LIKE>;<NAME>` payload.
    ///
    /// The payload is kept whole, including the `tterm-os;` prefix, so the
    /// session layer can split it the same way it splits an agent report. The
    /// local WSL shell integration sends it, and its identifiers are the ones
    /// `os-release` and `/etc/os-release` define: `ID` is the short name,
    /// `ID_LIKE` the compatible families, and `NAME` the pretty name.
    OsReport(String),
    /// A program asked for a notification.
    ///
    /// The payload is the one that follows the code: an iTerm2 message from
    /// OSC 9, `notify;…` from OSC 777, or kitty's metadata and text from OSC 99,
    /// which the core's `KittyNotificationAssembler` assembles because one
    /// notification may arrive in chunks.
    OscNotification {
        /// The OSC code that carried the request: 9, 777 or 99.
        code: u16,
        /// Everything between the code and the terminator.
        data: String,
    },
    /// An OSC 133 or OSC 633 prompt mark.
    Prompt,
    /// An OSC 133 or OSC 633 output mark; the shell is no longer at its prompt.
    CommandStarted,
    /// An OSC 133 or OSC 633 done mark, which ends the command that ran.
    CommandDone {
        /// The status the shell reported, when it reported one.
        exit_code: Option<i64>,
    },
    /// The command line an OSC 633 E mark reports, unescaped.
    CommandLine(String),
    /// A working-directory report from OSC 7 or OSC 9;9.
    Cwd(String),
}

/// One completed control string and what the session or the model made of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ScannedControl {
    /// The byte offset just past the terminator.
    pub(crate) end: usize,
    /// The session report this control string carries, when it carries one.
    pub(crate) report: Option<SessionReport>,
    /// The command mark this control string carries, when it carries one.
    pub(crate) mark: Option<CommandMark>,
    /// The shell explicitly redraws the whole prompt on resize.
    redraw_prompt: bool,
}

/// A completed command mark and the byte offset just past its terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CommandMarkEvent {
    /// The byte offset just past the terminator.
    pub(crate) end: usize,
    /// The parsed mark.
    pub(crate) mark: CommandMark,
    /// Whether the prompt advertises a complete redraw.
    pub(crate) redraw_prompt: bool,
}

/// Recognizes complete reports across arbitrary output chunk boundaries.
#[derive(Debug, Default)]
pub struct SessionReportScanner {
    framer: ControlStringFramer,
}

impl SessionReportScanner {
    /// Creates a scanner that keeps report payloads up to the shared bound.
    pub fn new() -> Self {
        Self {
            framer: ControlStringFramer::with_payload_codes(
                &REPORT_OSC_CODES,
                MAX_REPORT_PAYLOAD_BYTES,
            ),
        }
    }

    /// Creates the same scanner configured for the model's command marks.
    ///
    /// The framing state machine is shared with [`Self::new`], so both
    /// scanners split chunks and control strings at identical boundaries.
    pub(crate) fn for_command_marks() -> Self {
        Self {
            framer: ControlStringFramer::with_payload_codes(
                &COMMAND_MARK_OSC_CODES,
                MAX_COMMAND_MARK_PAYLOAD_BYTES,
            ),
        }
    }

    /// Scans one chunk and returns every complete report it contains.
    pub fn scan(&mut self, bytes: &[u8]) -> Vec<SessionReport> {
        self.scan_controls(bytes)
            .into_iter()
            .filter_map(|control| control.report)
            .collect()
    }

    /// Scans one chunk and returns the model's complete command marks.
    pub(crate) fn scan_command_marks(&mut self, bytes: &[u8]) -> Vec<CommandMarkEvent> {
        self.scan_controls(bytes)
            .into_iter()
            .filter_map(|control| {
                control.mark.map(|mark| CommandMarkEvent {
                    end: control.end,
                    mark,
                    redraw_prompt: control.redraw_prompt,
                })
            })
            .collect()
    }

    /// Scans one chunk and keeps both the report and the mark of each control.
    pub(crate) fn scan_controls(&mut self, bytes: &[u8]) -> Vec<ScannedControl> {
        let mut controls = Vec::new();
        self.framer.scan(bytes, |event| {
            Self::record(event, &mut controls);
        });
        controls
    }

    fn record(event: CompletedControlString<'_>, controls: &mut Vec<ScannedControl>) {
        if !event.payload_valid {
            return;
        }
        let Some(code) = event.code else {
            return;
        };
        let Ok(data) = std::str::from_utf8(event.payload) else {
            return;
        };
        let mut report = None;
        let mut mark = None;
        match code {
            7 => report = parse_cwd_report(7, data).map(SessionReport::Cwd),
            9 => report = osc9_report(data),
            99 => {
                report = Some(SessionReport::OscNotification {
                    code: 99,
                    data: data.to_owned(),
                });
            }
            133 | 633 => {
                mark = parse_command_mark(data);
                report = match mark {
                    Some(CommandMark::Prompt) => Some(SessionReport::Prompt),
                    Some(CommandMark::Output) => Some(SessionReport::CommandStarted),
                    Some(CommandMark::Done { exit_code }) => {
                        Some(SessionReport::CommandDone { exit_code })
                    }
                    None => command_line_report(data).map(SessionReport::CommandLine),
                };
            }
            777 => report = osc777_report(data),
            _ => {}
        }
        if report.is_some() || mark.is_some() {
            controls.push(ScannedControl {
                end: event.end,
                report,
                mark,
                redraw_prompt: mark == Some(CommandMark::Prompt)
                    && data.split(';').skip(1).any(|field| field == "redraw=1"),
            });
        }
    }
}

/// The report an OSC 9 payload carries: a working directory for ConEmu's
/// `9;9;…`, which `tTerm`'s scripts send, or an iTerm2 notification for
/// anything else, such as `ESC ] 9 ; Build done`.
fn osc9_report(data: &str) -> Option<SessionReport> {
    if !data.starts_with("9;") {
        return Some(osc_notification(9, data));
    }
    parse_cwd_report(9, data).map(SessionReport::Cwd)
}

/// The report an OSC 777 payload carries: `tterm-agent;…` is an agent's
/// state, `tterm-os;…` the local WSL shell's distribution, `notify;…` a
/// notification, and anything else belongs to another program.
fn osc777_report(data: &str) -> Option<SessionReport> {
    if data.starts_with("tterm-agent;") {
        Some(SessionReport::AgentReport(data.to_owned()))
    } else if data.starts_with("tterm-os;") && data.split(';').count() == 4 {
        // Exactly four fields are the report; a shorter one is another
        // program's payload, and a longer one would smuggle in extra fields.
        Some(SessionReport::OsReport(data.to_owned()))
    } else if data.starts_with("notify;") {
        Some(osc_notification(777, data))
    } else {
        None
    }
}

/// The command line an OSC 633 E mark carries, unescaped as VS Code's shell
/// integration spec sends it.
fn command_line_report(data: &str) -> Option<String> {
    if !data.starts_with("E;") {
        return None;
    }
    parse_shell_integration_command(data)
}

fn osc_notification(code: u16, data: &str) -> SessionReport {
    SessionReport::OscNotification {
        code,
        data: data.to_owned(),
    }
}

#[cfg(test)]
mod tests;
