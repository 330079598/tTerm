//! The serial service calls a tab's bar makes, and the seam tests answer them
//! through.
//!
//! Every action goes through one [`SerialRequest`]: a serial port is a device
//! no test may open, so the bar talks to a [`SerialBackend`] instead of the
//! services directly. Production installs [`LiveSerialBackend`], which runs the
//! call on the background executor because the session map's blocking locks
//! must never be taken on the window's thread; the serial window tests install
//! a recording backend and get their answers without a device.

use std::sync::Arc;

use gpui_kit::{App, Task};
use tterm_core::prompts::SessionKey;
use tterm_core::serial::history::{
    DeleteSerialSendInput, RecordSerialSendInput, SerialSend, SerialSendMode,
};
use tterm_core::serial::xmodem::{SerialReceiveFilesInput, SerialSendFilesInput, XmodemProtocol};
use tterm_core::serial::{
    PulseSerialLineInput, SendSerialBreakInput, SerialLine, SetSerialSignalsInput,
    SetSerialViewInput, WriteSerialBytesInput,
};
use tterm_core::services::AppServices;

/// The session generation one serial action belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SerialTarget {
    pub tab_id: String,
    pub session_nonce: u32,
}

/// One service call the bar makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SerialRequest {
    /// Sets one or both modem control lines, leaving a line out to keep it.
    SetSignals {
        dtr: Option<bool>,
        rts: Option<bool>,
    },
    /// Inverts a line for a moment, which resets many boards.
    PulseLine { line: SerialLine },
    /// Holds the line in a break for a moment.
    Break,
    /// Shows received bytes as hex, or as text again.
    SetView { hex: bool },
    /// Sends typed text the way the keyboard does, line ending included.
    WriteText { data: String },
    /// Sends bytes as they are, which the send bar's hex mode does.
    WriteBytes { data: Vec<u8> },
    /// The connection's sends, newest first.
    ListSends { connection_key: String },
    /// Records a send and answers with the connection's sends.
    RecordSend {
        connection_key: String,
        mode: SerialSendMode,
        text: String,
    },
    /// Forgets one send and answers with the connection's sends.
    DeleteSend { connection_key: String, id: String },
    /// Forgets everything the connection's send bar sent.
    ClearSends { connection_key: String },
    /// Starts an XMODEM or YMODEM upload of `paths`.
    SendFiles {
        protocol: XmodemProtocol,
        paths: Vec<String>,
    },
    /// Starts an XMODEM download into `destination`, or a YMODEM one into the
    /// folder it names.
    ReceiveFiles {
        protocol: XmodemProtocol,
        destination: String,
    },
}

impl SerialRequest {
    /// Runs the request against the shared services.
    async fn perform(
        self,
        services: &Arc<AppServices>,
        target: SerialTarget,
    ) -> Result<SerialReply, String> {
        let SerialTarget {
            tab_id,
            session_nonce,
        } = target;
        match self {
            Self::SetSignals { dtr, rts } => services
                .set_serial_signals(SetSerialSignalsInput {
                    tab_id,
                    session_nonce,
                    dtr,
                    rts,
                })
                .await
                .map(|()| SerialReply::Done),
            Self::PulseLine { line } => services
                .pulse_serial_line(PulseSerialLineInput {
                    tab_id,
                    session_nonce,
                    line,
                    duration_ms: None,
                })
                .await
                .map(|()| SerialReply::Done),
            Self::Break => services
                .send_serial_break(SendSerialBreakInput {
                    tab_id,
                    session_nonce,
                    duration_ms: None,
                })
                .await
                .map(|()| SerialReply::Done),
            Self::SetView { hex } => services
                .set_serial_view(SetSerialViewInput {
                    tab_id,
                    session_nonce,
                    hex,
                })
                .await
                .map(|()| SerialReply::Done),
            // A typed send goes out like the keyboard's keystrokes do, so the
            // backend turns the Enter into the line ending and the text into
            // the device's charset.
            Self::WriteText { data } => services
                .write_pty(
                    &SessionKey {
                        tab_id,
                        session_nonce,
                    },
                    data.as_bytes(),
                )
                .map(|()| SerialReply::Done),
            Self::WriteBytes { data } => services
                .write_serial_bytes(WriteSerialBytesInput {
                    tab_id,
                    session_nonce,
                    data,
                })
                .await
                .map(|()| SerialReply::Done),
            Self::ListSends { connection_key } => services
                .list_serial_sends(connection_key)
                .await
                .map(SerialReply::Sends),
            Self::RecordSend {
                connection_key,
                mode,
                text,
            } => services
                .record_serial_send(RecordSerialSendInput {
                    connection_key,
                    mode,
                    text,
                })
                .await
                .map(SerialReply::Sends),
            Self::DeleteSend { connection_key, id } => services
                .delete_serial_send(DeleteSerialSendInput { connection_key, id })
                .await
                .map(SerialReply::Sends),
            Self::ClearSends { connection_key } => services
                .clear_serial_sends(connection_key)
                .await
                .map(|()| SerialReply::Done),
            Self::SendFiles { protocol, paths } => services
                .serial_send_files(SerialSendFilesInput {
                    tab_id,
                    session_nonce,
                    protocol,
                    local_paths: paths,
                })
                .await
                .map(|()| SerialReply::Done),
            Self::ReceiveFiles {
                protocol,
                destination,
            } => services
                .serial_receive_files(SerialReceiveFilesInput {
                    tab_id,
                    session_nonce,
                    protocol,
                    destination,
                })
                .await
                .map(|()| SerialReply::Done),
        }
    }

    /// The send history changed, and `reply` carries the new list.
    pub(super) fn sends(reply: SerialReply) -> Vec<SerialSend> {
        match reply {
            SerialReply::Sends(sends) => sends,
            SerialReply::Done => Vec::new(),
        }
    }
}

/// What a request answered with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SerialReply {
    /// The call did what it was asked.
    Done,
    /// The connection's sends after the call.
    Sends(Vec<SerialSend>),
}

/// Where a serial tab's bar sends its calls.
pub(super) trait SerialBackend {
    /// Runs one request for `target`, answering on the returned task.
    fn run(
        &self,
        target: SerialTarget,
        request: SerialRequest,
        cx: &mut App,
    ) -> Task<Result<SerialReply, String>>;
}

/// The backend a running application uses: the shared services, off the
/// window's thread.
pub(super) struct LiveSerialBackend {
    services: Arc<AppServices>,
}

impl LiveSerialBackend {
    pub(super) fn new(services: Arc<AppServices>) -> Self {
        Self { services }
    }
}

impl SerialBackend for LiveSerialBackend {
    fn run(
        &self,
        target: SerialTarget,
        request: SerialRequest,
        cx: &mut App,
    ) -> Task<Result<SerialReply, String>> {
        let services = Arc::clone(&self.services);
        cx.background_executor()
            .spawn(async move { request.perform(&services, target).await })
    }
}

/// One call a test's bar made.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SerialCall {
    pub(super) target: SerialTarget,
    pub(super) request: SerialRequest,
}

/// A backend that records the calls made against it and keeps the send
/// history in memory, so a window test needs neither a port nor the database.
#[cfg(test)]
pub(super) struct RecordingSerialBackend {
    calls: std::cell::RefCell<Vec<SerialCall>>,
    sends: std::cell::RefCell<Vec<SerialSend>>,
    fail_next: std::cell::Cell<bool>,
    next_id: std::cell::Cell<usize>,
}

#[cfg(test)]
impl RecordingSerialBackend {
    pub(super) fn new() -> Self {
        Self {
            calls: std::cell::RefCell::new(Vec::new()),
            sends: std::cell::RefCell::new(Vec::new()),
            fail_next: std::cell::Cell::new(false),
            next_id: std::cell::Cell::new(1),
        }
    }

    /// Makes the next call answer with a failure.
    pub(super) fn fail_next(&self) {
        self.fail_next.set(true);
    }

    /// Every call the bar made, oldest first.
    pub(super) fn calls(&self) -> Vec<SerialCall> {
        self.calls.borrow().clone()
    }

    /// The requests among the calls, oldest first.
    pub(super) fn requests(&self) -> Vec<SerialRequest> {
        self.calls
            .borrow()
            .iter()
            .map(|call| call.request.clone())
            .collect()
    }

    /// The sends the bar recorded, newest first.
    pub(super) fn sends(&self) -> Vec<SerialSend> {
        self.sends.borrow().clone()
    }

    /// Answers a history request the way the database does.
    fn answer(&self, request: &SerialRequest) -> SerialReply {
        let connection_key = match request {
            SerialRequest::ListSends { connection_key }
            | SerialRequest::RecordSend { connection_key, .. }
            | SerialRequest::DeleteSend { connection_key, .. }
            | SerialRequest::ClearSends { connection_key } => connection_key.clone(),
            _ => return SerialReply::Done,
        };
        let mut sends = self.sends.borrow_mut();
        match request {
            SerialRequest::ListSends { .. } => {}
            SerialRequest::RecordSend { mode, text, .. } => {
                // The database keys a send by its connection, mode and text,
                // so sending the same thing again moves it to the top.
                sends.retain(|send| !(send.mode == *mode && send.text == *text));
                let id = self.next_id.get();
                self.next_id.set(id + 1);
                sends.insert(
                    0,
                    SerialSend {
                        id: format!("send-{id}"),
                        connection_key,
                        mode: *mode,
                        text: text.clone(),
                        sent_at: i64::try_from(id).unwrap_or_default(),
                    },
                );
                sends.truncate(tterm_core::serial::history::HISTORY_LIMIT);
            }
            SerialRequest::DeleteSend { id, .. } => sends.retain(|send| send.id != *id),
            SerialRequest::ClearSends { .. } => sends.clear(),
            _ => {}
        }
        SerialReply::Sends(sends.clone())
    }
}

#[cfg(test)]
impl SerialBackend for RecordingSerialBackend {
    fn run(
        &self,
        target: SerialTarget,
        request: SerialRequest,
        _cx: &mut App,
    ) -> Task<Result<SerialReply, String>> {
        self.calls.borrow_mut().push(SerialCall {
            target,
            request: request.clone(),
        });
        if self.fail_next.replace(false) {
            return Task::ready(Err("the port refused the request".to_string()));
        }
        Task::ready(Ok(self.answer(&request)))
    }
}
