//! Connecting the bridge to the local endpoint, hello and forwarding.

use std::time::Duration;
use tokio::io::{AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tterm_platform::native::local_endpoint;

use crate::endpoint::stream::TokioEndpointStream;
use crate::endpoint::{EndpointNames, discovery, hello, stream};
use crate::protocol::MAX_RESPONSE_BYTES;
use crate::server::connection::{ReadLineOutcome, read_line_limited};

use super::BridgeConfig;
use super::session::Event;

/// How long the replayed legacy initialize may wait for its response.
const REPLAY_TIMEOUT: Duration = Duration::from_secs(5);

/// A live endpoint connection with its background reader task.
pub(crate) struct Online {
    /// The write half of the endpoint stream.
    pub writer: WriteHalf<TokioEndpointStream>,
    /// The task forwarding endpoint lines to the session.
    pub reader_task: JoinHandle<()>,
}

/// Connects, sends hello, optionally replays initialize and starts reading.
pub(crate) async fn connect(
    config: &BridgeConfig,
    legacy_initialize: Option<Vec<u8>>,
    events: UnboundedSender<Event>,
) -> Result<Online, String> {
    let mut connection = open(config).await?;
    if let Some(initialize) = legacy_initialize {
        write_line(&mut connection.writer, &initialize).await?;
        let outcome = tokio::time::timeout(
            REPLAY_TIMEOUT,
            read_line_limited(&mut connection.reader, MAX_RESPONSE_BYTES),
        )
        .await
        .map_err(|_| {
            "The MCP endpoint did not answer the replayed initialize request.".to_string()
        })??;
        match outcome {
            ReadLineOutcome::Line(_) => {}
            ReadLineOutcome::Oversized => {
                return Err("The MCP endpoint sent an oversized response.".to_string());
            }
            ReadLineOutcome::Eof => {
                return Err("The MCP endpoint closed during initialize replay.".to_string());
            }
        }
    }
    let EndpointConnection { mut reader, writer } = connection;
    let reader_task = tokio::spawn(async move {
        loop {
            match read_line_limited(&mut reader, MAX_RESPONSE_BYTES).await {
                Ok(ReadLineOutcome::Line(line)) => {
                    if events.send(Event::EndpointLine(line)).is_err() {
                        break;
                    }
                }
                Ok(ReadLineOutcome::Oversized) => {
                    // An older endpoint can still emit an unbounded frame. Its id
                    // is unavailable after draining, but the next frame is valid.
                    let error = crate::protocol::jsonrpc::oversized_response(None);
                    if events
                        .send(Event::EndpointLine(error.to_string().into_bytes()))
                        .is_err()
                    {
                        break;
                    }
                }
                _ => {
                    let _ = events.send(Event::EndpointClosed);
                    break;
                }
            }
        }
    });
    Ok(Online {
        writer,
        reader_task,
    })
}

struct EndpointConnection {
    reader: BufReader<ReadHalf<TokioEndpointStream>>,
    writer: WriteHalf<TokioEndpointStream>,
}

async fn open(config: &BridgeConfig) -> Result<EndpointConnection, String> {
    let discovery_path = discovery::path(&config.ipc_dir, &config.identifier);
    let discovery = discovery::read(&discovery_path)?;
    if discovery.identifier != config.identifier {
        return Err(format!(
            "The MCP discovery file {} belongs to a different application identifier.",
            discovery_path.display()
        ));
    }
    let names = EndpointNames::for_identifier(&config.identifier);
    let connection = local_endpoint::connect(&config.ipc_dir, &names.name, &names.files)?;
    let token = connection.token().to_string();
    let stream = stream::into_tokio_stream(connection.into_stream())?;
    let (read_half, mut writer) = tokio::io::split(stream);
    let hello = hello::encode_hello(
        (!token.is_empty()).then_some(token.as_str()),
        std::process::id(),
        config.parent_pid,
        config.parent_name.clone(),
        config.tab_context.as_ref(),
        &config.narrowing,
    )?;
    write_line(&mut writer, &hello).await?;
    Ok(EndpointConnection {
        reader: BufReader::new(read_half),
        writer,
    })
}

/// Writes one newline-delimited message to an async stream.
pub(crate) async fn write_line<W>(writer: &mut W, line: &[u8]) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    writer
        .write_all(line)
        .await
        .map_err(|error| format!("Failed to write to the MCP endpoint: {error}"))?;
    writer
        .write_all(b"\n")
        .await
        .map_err(|error| format!("Failed to write to the MCP endpoint: {error}"))?;
    writer
        .flush()
        .await
        .map_err(|error| format!("Failed to flush the MCP endpoint stream: {error}"))
}
