//! Blocking stdio threads for the bridge.

use std::io::{BufRead, BufReader, Read, Write};
use std::thread::JoinHandle;
use tokio::sync::mpsc::UnboundedSender;

use super::session::Event;

/// Spawns the stdin reader thread, which detaches on return.
pub(crate) fn spawn_input<R>(reader: R, sender: UnboundedSender<Event>) -> Result<(), String>
where
    R: Read + Send + 'static,
{
    std::thread::Builder::new()
        .name("mcp-bridge-stdin".to_string())
        .spawn(move || read_input(reader, sender))
        .map(|_handle| ())
        .map_err(|error| format!("Failed to start the MCP bridge input thread: {error}"))
}

fn read_input<R: Read>(reader: R, sender: UnboundedSender<Event>) {
    let mut reader = BufReader::new(reader);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let limit = crate::protocol::MAX_LINE_BYTES;
        match (&mut reader)
            .take(limit as u64 + 2)
            .read_until(b'\n', &mut buffer)
        {
            Ok(0) => {
                let _ = sender.send(Event::StdinClosed);
                return;
            }
            Ok(_) => {
                let has_newline = buffer.last() == Some(&b'\n');
                if has_newline {
                    buffer.pop();
                    if buffer.last() == Some(&b'\r') {
                        buffer.pop();
                    }
                }
                if buffer.len() > limit {
                    if !has_newline {
                        let _ = reader.skip_until(b'\n');
                    }
                    let error = crate::protocol::jsonrpc::oversized_message_error();
                    let value = crate::protocol::jsonrpc::error_response(None, &error);
                    if sender
                        .send(Event::EndpointLine(value.to_string().into_bytes()))
                        .is_err()
                    {
                        return;
                    }
                    continue;
                }
                if sender
                    .send(Event::StdinLine(std::mem::take(&mut buffer)))
                    .is_err()
                {
                    return;
                }
            }
            Err(_) => {
                let _ = sender.send(Event::StdinClosed);
                return;
            }
        }
    }
}

/// Owns the stdout writer thread and flushes queued lines on finish.
pub(crate) struct OutputWriter {
    sender: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    handle: Option<JoinHandle<()>>,
}

impl OutputWriter {
    /// Spawns the stdout writer thread.
    pub(crate) fn spawn<W>(mut writer: W) -> Result<Self, String>
    where
        W: Write + Send + 'static,
    {
        let (sender, receiver) = std::sync::mpsc::channel::<Vec<u8>>();
        let handle = std::thread::Builder::new()
            .name("mcp-bridge-stdout".to_string())
            .spawn(move || {
                while let Ok(line) = receiver.recv() {
                    if writer.write_all(&line).is_err() {
                        break;
                    }
                    if writer.write_all(b"\n").is_err() {
                        break;
                    }
                    if writer.flush().is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| format!("Failed to start the MCP bridge output thread: {error}"))?;
        Ok(Self {
            sender: Some(sender),
            handle: Some(handle),
        })
    }

    /// Queues one newline-free protocol line for stdout.
    pub(crate) fn send_line(&self, line: Vec<u8>) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(line);
        }
    }

    /// Drops the queue and waits until every queued line is written.
    pub(crate) fn finish(&mut self) {
        self.sender.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for OutputWriter {
    fn drop(&mut self) {
        self.finish();
    }
}
