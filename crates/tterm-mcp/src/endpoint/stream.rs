//! Converts blocking platform endpoint streams into tokio streams.

use tterm_platform::native::local_endpoint::AcceptedStream;

#[cfg(unix)]
pub(crate) type TokioEndpointStream = tokio::net::UnixStream;

#[cfg(windows)]
pub(crate) type TokioEndpointStream = tokio::net::TcpStream;

#[cfg(not(any(unix, windows)))]
pub(crate) type TokioEndpointStream = tokio::io::DuplexStream;

/// Makes an accepted stream non-blocking and registers it with tokio.
#[cfg(unix)]
pub(crate) fn into_tokio_stream(stream: AcceptedStream) -> Result<TokioEndpointStream, String> {
    let AcceptedStream::Local(stream) = stream;
    stream
        .set_nonblocking(true)
        .map_err(|error| format!("Failed to prepare the MCP endpoint socket: {error}"))?;
    tokio::net::UnixStream::from_std(stream)
        .map_err(|error| format!("Failed to register the MCP endpoint socket: {error}"))
}

/// Makes an accepted stream non-blocking and registers it with tokio.
#[cfg(windows)]
pub(crate) fn into_tokio_stream(stream: AcceptedStream) -> Result<TokioEndpointStream, String> {
    let AcceptedStream::Loopback(stream) = stream;
    stream
        .set_nonblocking(true)
        .map_err(|error| format!("Failed to prepare the MCP endpoint socket: {error}"))?;
    tokio::net::TcpStream::from_std(stream)
        .map_err(|error| format!("Failed to register the MCP endpoint socket: {error}"))
}

/// Reports that local endpoints are unavailable on this platform.
#[cfg(not(any(unix, windows)))]
pub(crate) fn into_tokio_stream(_stream: AcceptedStream) -> Result<TokioEndpointStream, String> {
    Err("Local endpoints are not supported on this platform.".to_string())
}
