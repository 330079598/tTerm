//! Plain TCP transports share one duplex socket and terminal output path.
mod telnet;
#[cfg(test)]
mod tests;

use crate::core::{
    session::types::{PtyConnectionOptions, SessionPlan},
    state::{SessionExitSignal, SessionKind},
    supervisor::TabConnection,
};
use crate::terminal::types::PtyInput;
use crate::terminal::{encoding::TerminalEncoding, io_batcher::TerminalOutputSender};
use std::{io, time::Duration};
use telnet::Telnet;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::{mpsc, watch},
};

pub(crate) fn configure(
    plan: &mut SessionPlan,
    connection: PtyConnectionOptions,
) -> Result<(), String> {
    let host = connection.host.as_deref().unwrap_or_default().trim();
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() || host.contains(char::is_whitespace) || host.contains(char::is_control) {
        return Err("Enter a host name or IP address.".into());
    }
    plan.port = connection
        .port
        .or((plan.kind == SessionKind::Telnet).then_some(23))
        .filter(|p| *p != 0)
        .ok_or("Enter a port between 1 and 65535.")?;
    plan.host = Some(host.to_owned());
    plan.profile_id = connection.profile_id;
    plan.profile_name = connection
        .profile_name
        .unwrap_or_else(|| format!("{host}:{}", plan.port));
    plan.encoding = TerminalEncoding::from_label(connection.encoding.as_deref());
    Ok(())
}

/// The tab owns the socket task. Closing it also cancels pending DNS and writes.
pub struct ActiveNetwork {
    input: PtyInput,
    size: watch::Sender<(u16, u16)>,
    encoding: TerminalEncoding,
    task: tokio::task::JoinHandle<()>,
}

impl ActiveNetwork {
    pub(crate) fn send(&self, data: &[u8]) -> io::Result<()> {
        self.input
            .send(self.encoding.encode_input(data).into_owned())
    }

    pub(crate) fn resize(&self, rows: u16, cols: u16) {
        self.size.send_replace((rows, cols));
    }
}

impl Drop for ActiveNetwork {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(crate) fn spawn(tab: &TabConnection, rows: u16, cols: u16) -> ActiveNetwork {
    let (tx, rx) = mpsc::unbounded_channel();
    let input = PtyInput::over_channel_in(tx, tab.channel.tasks.clone());
    let (size, changes) = watch::channel((rows, cols));
    let encoding = tab.plan.encoding;
    let kind = tab.plan.kind;
    let host = tab.plan.host.clone().unwrap_or_default();
    let port = tab.plan.port;
    let id = tab.channel.tab_id.clone();
    let log = tab.app.log.clone();
    let sink = tab.channel.sink.clone();
    let exit = tab.exit_tx.clone();
    let mut output = TerminalOutputSender::spawn(&id, tab.channel.sink.clone())
        .with_output_counter(input.output_counter());
    let guard = tab.channel.tasks.begin();
    let task = tab.runtime_handle.spawn(async move {
        let _guard = guard;
        let mut decoder = encoding.output_decoder();
        let result = run(
            (&host, port),
            kind,
            rx,
            changes,
            || {
                let _ = sink.state_changed(
                    crate::events::ssh::SshConnectionProgressPayload::new(
                        "ready",
                        format!("Connected to {host}:{port}"),
                    )
                    .host(host.clone(), port),
                );
            },
            |bytes| {
                let bytes = match decoder.as_mut() {
                    Some(d) => d.decode(&bytes),
                    None => bytes,
                };
                crate::session_log::record_output(&log, &id, &bytes);
                output.send(bytes);
            },
        )
        .await;
        output.finish();
        let signal = match result {
            Ok(()) => SessionExitSignal::Terminated,
            Err(err) => {
                SessionExitSignal::NonRecoverable(format!("{} {host}:{port}: {err}", kind.as_str()))
            }
        };
        let _ = exit.send(signal);
    });
    ActiveNetwork {
        input,
        size,
        encoding,
        task,
    }
}

async fn run(
    target: (&str, u16),
    kind: SessionKind,
    mut input: mpsc::UnboundedReceiver<Vec<u8>>,
    mut size: watch::Receiver<(u16, u16)>,
    ready: impl FnOnce(),
    mut output: impl FnMut(Vec<u8>),
) -> io::Result<()> {
    let socket =
        tokio::time::timeout(Duration::from_secs(15), TcpStream::connect(target)).await??;
    socket.set_nodelay(true)?;
    ready();
    let (mut reader, mut writer) = socket.into_split();
    let mut telnet = (kind == SessionKind::Telnet).then(Telnet::default);
    let mut buffer = [0; 16384];
    let mut pending = Vec::new();
    let mut sent = 0;
    if let Some(codec) = &mut telnet {
        codec.resize(*size.borrow_and_update(), &mut pending);
    }
    // Keep reading while a paste is draining. A peer may block on its own
    // output before reading the rest of our input. Bound queued replies to
    // repeated option requests from a peer that never reads.
    const MAX_PENDING: usize = 1024 * 1024;
    loop {
        tokio::select! {
            result = reader.read(&mut buffer), if pending.len() < MAX_PENDING => {
                let count = result?;
                if count == 0 {
                    return Ok(());
                }
                let bytes = match &mut telnet {
                    Some(codec) => codec.receive(&buffer[..count], &mut pending),
                    None => buffer[..count].to_vec(),
                };
                if !bytes.is_empty() {
                    output(bytes);
                }
            }
            data = input.recv(), if pending.is_empty() => {
                let Some(data) = data else { return Ok(()) };
                if telnet.is_some() {
                    Telnet::input(&data, &mut pending);
                } else {
                    pending = data;
                }
            }
            changed = size.changed(), if kind.capabilities().resize && pending.len() < MAX_PENDING => {
                if changed.is_err() {
                    return Ok(());
                }
                if let Some(codec) = &mut telnet {
                    codec.resize(*size.borrow_and_update(), &mut pending);
                }
            }
            result = writer.write(&pending[sent..]), if !pending.is_empty() => {
                let n = result?;
                if n == 0 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                sent += n;
                if sent == pending.len() {
                    pending.clear();
                    sent = 0;
                }
            }
        }
    }
}
